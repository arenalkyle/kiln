//! The Session bar, at the far left or right of the window: the Claude and Shell buttons and the list of every tab (terminals,
//! File, diff and document tabs), the only tab list there is. One number is one terminal;
//! [`Numbers`] hands them out.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use gpui::{
    Anchor, AnyElement, App, Context, Entity, FocusHandle, Hsla, IntoElement, KeyDownEvent,
    Keystroke, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, Render, SharedString,
    Subscription, Task, Window, anchored, deferred, div, prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme, Icon, IconName, Sizable};
use kiln_core::clock::Clock;
use kiln_core::settings::Side;
use kiln_core::terminal::{AgentPhase, TerminalId};
use kiln_core::time::OffsetDateTime;
use kiln_core::windows::WindowId;

use crate::cards_panel::CardsPanel;
use crate::live_card::{vitals_line, vitals_of};
use crate::motion::{IconSwap, busy_after, pulse, wipe_in};
use crate::start_box::{StartBox, StartBoxEvent};
use crate::terminal_area::{AreaEvent, GoToSession, TerminalArea};
use crate::terminal_header::short_folder;
use crate::terminal_window::DragTab;
use crate::tokens::{HIT_TARGET, radius, space, text};
use crate::ui::{Pulses, hit_box};
use crate::waiting::WaitingFor;
use crate::warnings_model;

/// Two 28 px buttons, 4 px between them and 4 px around. The 1 px border on the terminals' side is
/// part of the 4 px there.
const WIDTH: f32 = 68.0;

/// The side of the window the bar is on, in every window.
pub(crate) fn side_of(area: &Entity<TerminalArea>, cx: &App) -> Side {
    area.read(cx)
        .settings()
        .map_or(Side::Left, |s| s.panel_sides.sessions)
}

/// Where each entry was last drawn, for the end-to-end tests to click and drag.
#[cfg(test)]
pub(crate) mod rows {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use gpui::{Bounds, Pixels};
    use kiln_core::terminal::TerminalId;

    thread_local! {
        pub(crate) static BOUNDS: RefCell<HashMap<TerminalId, Bounds<Pixels>>> =
            RefCell::default();
        pub(crate) static PLACES: RefCell<HashMap<(TerminalId, usize), Bounds<Pixels>>> =
            RefCell::default();
        /// The open popover or menu.
        pub(crate) static POPOVER: std::cell::Cell<Bounds<Pixels>> = Default::default();
    }
}

/// The numbers of the open terminals, across all windows: a new one gets the lowest free number,
/// and a number is free once its terminal is gone.
#[derive(Debug, Default)]
pub struct Numbers {
    by_terminal: BTreeMap<TerminalId, u32>,
}

impl Numbers {
    /// The terminal's number; a new terminal gets the lowest free one.
    pub fn assign(&mut self, terminal: TerminalId) -> u32 {
        if let Some(number) = self.get(terminal) {
            return number;
        }
        let number = (1..)
            .find(|n| !self.taken(*n))
            .expect("fewer terminals than numbers");
        self.by_terminal.insert(terminal, number);
        number
    }

    fn taken(&self, number: u32) -> bool {
        self.by_terminal.values().any(|n| *n == number)
    }

    /// Numbers brought back terminals again: each gets the number it had when that is free, then
    /// the others get the lowest free ones, in the order given.
    pub fn restore(&mut self, terminals: &[(TerminalId, Option<u32>)]) {
        let held: Vec<(TerminalId, Option<u32>)> = terminals
            .iter()
            .filter(|(t, _)| self.by_terminal.remove(t).is_some())
            .copied()
            .collect();
        for &(terminal, wanted) in &held {
            if let Some(n) = wanted.filter(|n| *n > 0 && !self.taken(*n)) {
                self.by_terminal.insert(terminal, n);
            }
        }
        for (terminal, _) in held {
            self.assign(terminal);
        }
    }

    pub fn remove(&mut self, terminal: TerminalId) {
        self.by_terminal.remove(&terminal);
    }

    pub fn get(&self, terminal: TerminalId) -> Option<u32> {
        self.by_terminal.get(&terminal).copied()
    }

    /// Open terminals with their numbers, lowest first.
    pub fn list(&self) -> Vec<(u32, TerminalId)> {
        let mut list: Vec<_> = self.by_terminal.iter().map(|(t, n)| (*n, *t)).collect();
        list.sort_unstable();
        list
    }
}

/// What a button of the bar starts, and what a terminal is at the moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Launch {
    /// A shell with the agent command typed into it.
    Claude,
    Shell,
}

impl Launch {
    fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Shell => "Shell",
        }
    }
}

/// What a terminal is right now, however it got there: Claude while Claude Code runs in it
/// (`detected`, from its process tree) or is being typed into it, else a shell.
pub fn kind_of(alive: bool, phase: AgentPhase, detected: bool) -> Launch {
    let typed = matches!(phase, AgentPhase::Starting | AgentPhase::Running);
    if alive && (detected || typed) {
        Launch::Claude
    } else {
        Launch::Shell
    }
}

/// The mark that tells Claude from a shell: a spark in the accent colour, or a prompt in grey.
pub fn kind_icon(
    terminal: TerminalId,
    place: &'static str,
    kind: Launch,
    theme: &gpui_component::Theme,
) -> IconSwap {
    let (icon, color) = match kind {
        Launch::Claude => (IconName::Asterisk, theme.primary),
        Launch::Shell => (IconName::SquareTerminal, theme.muted_foreground),
    };
    IconSwap::new(SharedString::from(format!("{place}-{}", terminal.0)), icon).color(color)
}

/// Where a new Session starts: the focused terminal's folder while it exists, else the
/// Workspace root.
pub fn start_folder(current: Option<PathBuf>, root: &Path) -> PathBuf {
    current
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| root.to_path_buf())
}

fn button_tip(launch: Launch) -> &'static str {
    match launch {
        Launch::Claude => "Claude. Right-click or hold for folder and account",
        Launch::Shell => "Shell. Right-click or hold for folder and account",
    }
}

/// A terminal's entry name for screen readers: its kind and number, e.g. "Claude 3".
fn entry_name(kind: Launch, number: Option<u32>) -> String {
    match number {
        Some(n) => format!("{} {n}", kind.name()),
        None => kind.name().to_owned(),
    }
}

/// The idle alert in a terminal entry's tooltip and accessible name.
const IDLE_WORDS: &str = "no message for a while";

/// In the tooltip and accessible name of an entry whose Session has a page open.
const BROWSER_WORDS: &str = "has a browser page";

/// A terminal entry's tooltip: kind and title, then the Ticket and the folder when there are any.
fn terminal_tip(kind: Launch, title: &str, ticket: Option<&str>, folder: Option<&str>) -> String {
    let mut parts = vec![format!("{}: {title}", kind.name())];
    parts.extend(ticket.map(str::to_owned));
    parts.extend(folder.map(str::to_owned));
    parts.join(" \u{b7} ")
}

/// A typed folder path, `~/` meaning the home folder.
pub(crate) fn typed_folder(typed: &str) -> PathBuf {
    let typed = typed.trim();
    match (typed.strip_prefix("~/"), std::env::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(typed),
    }
}

/// How long a button is held to open its box.
const LONG_PRESS: std::time::Duration = std::time::Duration::from_millis(500);

/// The popover beside a button or an entry.
#[derive(Clone, Copy)]
enum Popover {
    /// The start box of the Claude or Shell button.
    Start,
    /// The right-click menu of an entry, and where it was pressed (none by keyboard).
    Entry(TerminalId, Option<Point<Pixels>>),
}

/// What the menu of an entry offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Card,
    Browser,
    GiveBack,
    Close,
}

impl Action {
    fn name(self) -> &'static str {
        match self {
            Self::Card => "Session card",
            Self::Browser => "Browser",
            Self::GiveBack => "Give back",
            Self::Close => "Close",
        }
    }
}

/// The entry menu's items, in order: what the entry has, then Close. `taken` is a Ticket taken
/// over from its Ghost.
fn actions(card: bool, browser: bool, taken: bool) -> Vec<Action> {
    [
        card.then_some(Action::Card),
        browser.then_some(Action::Browser),
        taken.then_some(Action::GiveBack),
        Some(Action::Close),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The menu key, or Shift+F10.
fn is_menu_key(stroke: &Keystroke) -> bool {
    let m = stroke.modifiers;
    match stroke.key.as_str() {
        "menu" => !m.modified(),
        "f10" => m.shift && !m.control && !m.alt && !m.platform,
        _ => false,
    }
}

/// In the tooltip and accessible name of a File or document tab with unsaved edits.
const UNSAVED_WORDS: &str = "unsaved changes";

/// The one mark on an entry's icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Badge {
    Waiting,
    Warning,
    Idle,
    /// A dot.
    Unsaved,
}

/// The most urgent mark: waiting, then warnings, then idle, then unsaved edits.
fn badge(waiting: bool, warnings: usize, idle: bool, unsaved: bool) -> Option<Badge> {
    if waiting {
        Some(Badge::Waiting)
    } else if warnings > 0 {
        Some(Badge::Warning)
    } else if idle {
        Some(Badge::Idle)
    } else if unsaved {
        Some(Badge::Unsaved)
    } else {
        None
    }
}

/// Whether a terminal's number is struck through: it has exited, whether shown or hidden.
fn struck(exit: Option<u32>) -> bool {
    exit.is_some()
}

/// Every mark in words, the most urgent first.
fn mark_words(
    waiting: Option<WaitingFor>,
    warnings: usize,
    idle: bool,
    unsaved: bool,
) -> Vec<String> {
    let mut words: Vec<String> = waiting.map(|w| w.words().to_owned()).into_iter().collect();
    if warnings > 0 {
        words.push(warnings_model::count_tip(warnings));
    }
    if idle {
        words.push(IDLE_WORDS.to_owned());
    }
    if unsaved {
        words.push(UNSAVED_WORDS.to_owned());
    }
    words
}

/// An entry's name for screen readers: what it is, then all that its icon and tooltip say.
fn accessible_name(base: &str, exit: Option<u32>, browser: bool, marks: &[String]) -> String {
    let mut parts = vec![base.to_owned()];
    parts.extend(exit.map(|code| format!("exited {code}")));
    parts.extend(marks.iter().cloned());
    if browser {
        parts.push(BROWSER_WORDS.to_owned());
    }
    parts.join(", ")
}

/// A run of entries under one heading.
#[derive(Debug, PartialEq, Eq)]
struct Group {
    /// None: no heading.
    folder: Option<PathBuf>,
    members: Vec<usize>,
}

/// The order the bar lists its tabs in, given for each tab whether it is a terminal and its
/// folder: terminals by folder, the folders in the order of their first terminal; then File, diff
/// and document tabs. Terminals with no known folder come first, without a heading.
fn grouped(tabs: &[(bool, Option<&Path>)]) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    let mut others = Vec::new();
    for (i, &(terminal, folder)) in tabs.iter().enumerate() {
        if !terminal {
            others.push(i);
            continue;
        }
        match groups.iter_mut().find(|g| g.folder.as_deref() == folder) {
            Some(group) => group.members.push(i),
            None => groups.push(Group {
                folder: folder.map(Path::to_path_buf),
                members: vec![i],
            }),
        }
    }
    groups.sort_by_key(|g| g.folder.is_some());
    if !others.is_empty() {
        groups.push(Group {
            folder: None,
            members: others,
        });
    }
    groups
}

/// A folder's heading: its last name part, the tooltip with the full path, and the name for screen
/// readers. When another folder in the bar has the same name, both of the latter name the parent.
fn heading(folder: &Path, all: &[&Path]) -> (String, String, String) {
    let last = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
    let name = last(folder).unwrap_or_else(|| folder.display().to_string());
    let full = folder.display().to_string();
    let twin = all
        .iter()
        .any(|&other| other != folder && last(other).as_deref() == Some(name.as_str()));
    match folder.parent().and_then(last).filter(|_| twin) {
        Some(parent) => {
            let told = format!("{name} in {parent}");
            (name, format!("{told}\n{full}"), told)
        }
        None => (name.clone(), full, name),
    }
}

/// What an entry's tab shows.
#[derive(Clone, Copy)]
enum Mark {
    Terminal(Launch),
    File,
    Diff,
    Document,
    Graph,
}

/// One tab in the bar.
struct Entry {
    terminal: TerminalId,
    /// Terminals only.
    number: Option<u32>,
    /// The tab in front of this window's focused pane.
    focused: bool,
    /// In front of some pane, in this window or another.
    shown: bool,
    exit: Option<u32>,
    mark: Mark,
    /// Terminals only: what they are grouped by.
    folder: Option<PathBuf>,
    /// File, diff and document tabs only: their title.
    label: SharedString,
    tip: SharedString,
    /// The Session's clock and context, for the tooltip's second line.
    vitals: (Option<Clock>, Option<u32>),
    /// `Some(open)` while the Session's browser has a page.
    browser: Option<bool>,
    /// The Session's unseen warnings.
    warnings: usize,
    /// The Session with a live card, for the card button.
    card: Option<String>,
    waiting: Option<WaitingFor>,
    /// The idle alert is up.
    idle: bool,
    /// File and document tabs only.
    unsaved: bool,
    /// The account's colour, on a Session's entry once there is more than one account.
    edge: Option<Hsla>,
}

/// The visible Claude and Shell buttons: 24 px high, side by side, inside a 28 px hit target.
const BUTTON_HEIGHT: gpui::Pixels = px(24.0);
const BUTTON_WIDTH: gpui::Pixels = px(28.0);
/// The marks on the Claude and Shell buttons.
const SHELL_ICON: gpui::Pixels = px(14.0);
const SPARK_ICON: gpui::Pixels = px(18.0);

const KIND_PLACE: Pixels = px(18.0);
const NUMBER_PLACE: Pixels = px(18.0);
const MARK_PLACE: Pixels = px(14.0);
const PLACE_GAP: Pixels = px(2.0);

#[cfg_attr(not(test), allow(unused_variables))]
fn place(terminal: TerminalId, at: usize, width: Pixels) -> gpui::Div {
    let place = div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(width);
    #[cfg(test)]
    let place = place.child(
        gpui::canvas(
            move |bounds, _, _| {
                rows::PLACES.with_borrow_mut(|p| p.insert((terminal, at), bounds));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full(),
    );
    place
}

pub struct SessionBar {
    area: Entity<TerminalArea>,
    window: WindowId,
    /// The card panel of this window, for the card button.
    cards_panel: Entity<CardsPanel>,
    popover: Option<Popover>,
    /// The entries' focus handles, so that an entry keeps the focus when it moves.
    focus: HashMap<TerminalId, FocusHandle>,
    /// Where Esc on an entry puts the keyboard back, after the shortcut brought it here.
    came_from: Option<FocusHandle>,
    /// The focus handles of the open menu's items.
    item_focus: [FocusHandle; 4],
    /// Where the keyboard was before a menu took it.
    return_to: Option<FocusHandle>,
    /// Around the open popover: the focus leaving it closes it.
    popover_focus: FocusHandle,
    start_box: Entity<StartBox>,
    /// A button being held: when the time is up, its box opens.
    press: Option<Task<()>>,
    /// The press opened the box, so its release starts nothing.
    long_pressed: bool,
    pulses: Pulses,
    #[cfg(test)]
    pub(crate) forced_marks: HashMap<TerminalId, Badge>,
    _subs: Vec<Subscription>,
}

impl SessionBar {
    pub fn new(
        area: Entity<TerminalArea>,
        id: WindowId,
        cards_panel: Entity<CardsPanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let start_box = cx.new(|cx| StartBox::new(area.clone(), window, cx));
        let popover_focus = cx.focus_handle();
        let subs = vec![
            cx.observe(&area, |_, _, cx| cx.notify()),
            cx.subscribe_in(&area, window, |this, _, ev: &AreaEvent, window, cx| {
                match ev {
                    AreaEvent::FocusSessionBar(at) if *at == this.window => {
                        this.take_focus(window, cx);
                    }
                    AreaEvent::OpenStartBox(at) if *at == this.window => {
                        this.open_box(Launch::Claude, window, cx);
                    }
                    _ => {}
                }
            }),
            // Tab, a shortcut or a click took the keyboard elsewhere: it stays there. A window that
            // only loses the front keeps its focused element, so the popover stays.
            cx.on_focus_out(&popover_focus, window, |this, _, window, cx| {
                if !this.popover_has_focus(window, cx) {
                    this.popover = None;
                    this.return_to = None;
                    cx.notify();
                }
            }),
            cx.subscribe_in(
                &start_box,
                window,
                |this, _, ev: &StartBoxEvent, window, cx| match ev {
                    StartBoxEvent::Start {
                        launch,
                        folder,
                        account,
                    } => {
                        this.close_menu(window, cx);
                        this.start(*launch, Some((folder.clone(), account.clone())), cx);
                    }
                    StartBoxEvent::Close => this.close_menu(window, cx),
                },
            ),
        ];
        Self {
            area,
            window: id,
            cards_panel,
            popover: None,
            focus: HashMap::new(),
            came_from: None,
            item_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            return_to: None,
            popover_focus,
            start_box,
            press: None,
            long_pressed: false,
            pulses: Pulses::default(),
            #[cfg(test)]
            forced_marks: HashMap::new(),
            _subs: subs,
        }
    }

    fn start(
        &mut self,
        launch: Launch,
        chosen: Option<(PathBuf, Option<String>)>,
        cx: &mut Context<Self>,
    ) {
        self.popover = None;
        self.pulses.fire(launch.name());
        let id = self.window;
        self.area
            .update(cx, |a, acx| a.start_in(id, launch, chosen, acx));
        cx.notify();
    }

    /// Opens the start box of `launch` and gives it the keyboard.
    pub(crate) fn open_box(&mut self, launch: Launch, window: &mut Window, cx: &mut Context<Self>) {
        if !self.popover_has_focus(window, cx) {
            self.return_to = window.focused(cx);
        }
        self.popover = Some(Popover::Start);
        self.start_box
            .update(cx, |b, cx| b.open(launch, window, cx));
        cx.notify();
    }

    /// The start box, open or not (tests).
    #[cfg(test)]
    pub(crate) fn start_box(&self) -> &Entity<StartBox> {
        &self.start_box
    }

    /// Gives the keyboard to the entry of the tab in front, where Tab goes on through the bar.
    fn take_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let front = self.area.read(cx).active_terminal(self.window);
        let Some(entry) = front.and_then(|t| self.focus.get(&t)).cloned() else {
            return;
        };
        if !self.focus.values().any(|f| f.is_focused(window)) {
            self.came_from = window.focused(cx);
        }
        window.focus(&entry, cx);
        cx.notify();
    }

    /// Whether the keyboard is in the open popover.
    fn popover_has_focus(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.item_focus.iter().any(|f| f.is_focused(window))
            || self.start_box.read(cx).has_focus(window, cx)
            || self.popover_focus.contains_focused(window, cx)
    }

    /// Opens a popover and gives its first item the keyboard.
    fn open_menu(&mut self, popover: Popover, window: &mut Window, cx: &mut Context<Self>) {
        if !self.popover_has_focus(window, cx) {
            self.return_to = window.focused(cx);
        }
        self.popover = Some(popover);
        window.focus(&self.item_focus[0], cx);
        cx.notify();
    }

    /// Closes the popover and puts the keyboard back where it was.
    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let held = self.popover_has_focus(window, cx);
        self.popover = None;
        if let Some(back) = self.return_to.take().filter(|_| held) {
            window.focus(&back, cx);
        }
        cx.notify();
    }

    /// Does an entry menu item's work.
    fn act(
        &mut self,
        action: Action,
        terminal: TerminalId,
        shown: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = match self.popover {
            Some(Popover::Entry(_, at)) => at,
            _ => None,
        };
        self.close_menu(window, cx);
        let id = self.window;
        match action {
            Action::Card => {
                let session = self
                    .area
                    .read(cx)
                    .session_in(terminal)
                    .map(|s| s.id.clone());
                if let Some(session) = session {
                    self.cards_panel.update(cx, |p, pcx| {
                        p.toggle_session(session, SESSION_CARD, at, window, pcx);
                    });
                }
            }
            Action::Browser => self.area.update(cx, |a, acx| {
                let open = a.browser_panel(terminal).is_some();
                a.show_numbered(id, terminal, acx);
                if !open || shown {
                    a.toggle_browser_panel(terminal, acx);
                }
            }),
            Action::GiveBack => self.area.update(cx, |a, acx| {
                if let Some(ticket) = a.ghost_of(terminal).map(str::to_owned) {
                    a.give_back_ghost(&ticket, acx);
                }
            }),
            Action::Close => self.area.update(cx, |a, acx| a.close_tab(terminal, acx)),
        }
    }

    /// One item of a menu: a 28 px row that takes the keyboard.
    fn menu_item(
        &self,
        index: usize,
        label: &'static str,
        selected: bool,
        on: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let hover = theme.border;
        div()
            .id(label)
            .role(gpui::accesskit::Role::MenuItem)
            .aria_label(label)
            .aria_selected(selected)
            .track_focus(&self.item_focus[index])
            .flex()
            .flex_none()
            .items_center()
            .h(HIT_TARGET)
            .px(space::SM)
            .rounded(radius::SM)
            .border_1()
            .border_color(gpui::transparent_black())
            .cursor_pointer()
            .when(selected, |d| d.bg(theme.list_active))
            .hover(move |d| d.bg(hover))
            .focus(move |d| d.border_color(theme.ring))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                on(this, window, cx);
            }))
            .child(label)
            .into_any_element()
    }

    /// The frame of a popover, beside what opened it and past the bar's edge towards the middle of
    /// the window. Esc and a press outside close it; the arrows move between its `items`.
    fn render_popover(
        &self,
        content: AnyElement,
        items: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let popover = div()
            .id("bar-popover")
            .track_focus(&self.popover_focus)
            .occlude()
            .p(space::XS)
            .rounded(radius::MD)
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_size(text::SMALL)
            .on_mouse_down_out(cx.listener(|this, _, window, cx| this.close_menu(window, cx)))
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                let step = match ev.keystroke.key.as_str() {
                    "escape" => {
                        cx.stop_propagation();
                        this.close_menu(window, cx);
                        return;
                    }
                    "down" => 1,
                    "up" => items.saturating_sub(1),
                    _ => return,
                };
                let at = this.item_focus[..items]
                    .iter()
                    .position(|f| f.is_focused(window));
                if let Some(at) = at {
                    cx.stop_propagation();
                    window.focus(&this.item_focus[(at + step) % items], cx);
                    cx.notify();
                }
            }))
            .child(content);
        #[cfg(test)]
        let popover = popover.child(
            gpui::canvas(|bounds, _, _| rows::POPOVER.set(bounds), |_, _, _, _| {})
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
        );
        let (corner, x) = match side_of(&self.area, cx) {
            Side::Left => (Anchor::TopLeft, px(WIDTH) - space::XS),
            Side::Right => (Anchor::TopRight, -space::XS),
        };
        deferred(
            div().absolute().top_0().left(x).child(
                anchored()
                    .anchor(corner)
                    .snap_to_window()
                    .child(wipe_in("bar-popover-wipe", popover)),
            ),
        )
        .into_any_element()
    }

    /// At `.on_click(cx.listener(move |this, _, _, cx|`: Enter and Space reach the focused button
    /// only; it stops the click so the box does not start twice.
    ///
    /// At `let button = match launch`: One primary action.
    ///
    /// At `hit_box()`: The whole 28 px box starts a Session on click; the button inside is only
    /// drawn.
    fn render_button(&self, launch: Launch, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let name = launch.name();
        let button = Button::new(SharedString::from(format!("bar-{name}")))
            .small()
            .h(BUTTON_HEIGHT)
            .w(BUTTON_WIDTH)
            .accessibility_label(name)
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.click(launch, cx);
            }));
        let button = match launch {
            Launch::Claude => button
                .child(Icon::new(IconName::Asterisk).size(SPARK_ICON))
                .primary(),
            Launch::Shell => button
                .child(Icon::new(IconName::SquareTerminal).size(SHELL_ICON))
                .outline(),
        };
        hit_box()
            .id(SharedString::from(format!("bar-hit-{name}")))
            .relative()
            .cursor_pointer()
            .tooltip(move |window, cx| Tooltip::new(button_tip(launch)).build(window, cx))
            .on_click(cx.listener(move |this, _, _, cx| this.click(launch, cx)))
            .capture_any_mouse_down(cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                if ev.button == MouseButton::Left {
                    this.hold(launch, window, cx);
                }
            }))
            .capture_any_mouse_up(cx.listener(|this, _: &MouseUpEvent, _, _| this.press = None))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| {
                    this.press = None;
                    this.long_pressed = false;
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.open_box(launch, window, cx);
                }),
            )
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                if is_menu_key(&ev.keystroke) {
                    cx.stop_propagation();
                    this.open_box(launch, window, cx);
                }
            }))
            .child(button)
            .children(pulse(
                match launch {
                    Launch::Claude => "bar-pulse-claude",
                    Launch::Shell => "bar-pulse-shell",
                },
                self.pulses.count(name),
                theme.foreground,
            ))
            .into_any_element()
    }

    /// A click starts at once, unless the press that ends here opened the box.
    fn click(&mut self, launch: Launch, cx: &mut Context<Self>) {
        self.press = None;
        if !std::mem::take(&mut self.long_pressed) {
            self.start(launch, None, cx);
        }
    }

    fn hold(&mut self, launch: Launch, window: &mut Window, cx: &mut Context<Self>) {
        self.long_pressed = false;
        self.press = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(LONG_PRESS).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.long_pressed = true;
                this.open_box(launch, window, cx);
            });
        }));
    }

    /// The two buttons side by side, and the popover of whichever was right-clicked.
    fn render_buttons(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut row = div()
            .relative()
            .flex()
            .flex_none()
            .w_full()
            .gap(space::XS)
            .child(self.render_button(Launch::Claude, cx))
            .child(self.render_button(Launch::Shell, cx));
        if matches!(self.popover, Some(Popover::Start)) {
            let content = self.start_box.clone().into_any_element();
            row = row.child(self.render_popover(content, 0, cx));
        }
        row.into_any_element()
    }

    /// The tabs of every window: terminals by number, then the other tabs as they opened.
    ///
    /// At `Mark::Terminal(kind) =>`: A terminal's entry shows only its icon and number, the others
    /// their icon; the rest is in the tip.
    fn entries(&self, cx: &Context<Self>) -> Vec<Entry> {
        let area = self.area.read(cx);
        let windows = area.windows();
        let numbers = area.numbers();
        let focused = area.active_terminal(self.window);
        let home = std::env::home_dir();
        let mut ids = windows.terminal_ids();
        ids.sort_by_key(|t| (numbers.get(*t).unwrap_or(u32::MAX), *t));
        ids.into_iter()
            .filter_map(|terminal| {
                let (at, pane) = windows.pane_of(terminal)?;
                let layout = windows.layout(at)?;
                let shown = layout.shows(pane)
                    && layout
                        .pane(pane)?
                        .active_tab()
                        .is_some_and(|t| t.terminal == terminal);
                let tab = windows.tab(terminal)?;
                let title = area.tab_label(tab);
                let unsaved = area
                    .file_view(terminal)
                    .is_some_and(|v| v.read(cx).is_dirty())
                    || area
                        .doc_view(terminal)
                        .is_some_and(|v| v.read(cx).unsaved_text(cx).is_some());
                let number = numbers.get(terminal);
                let mark = if tab.spec.diff.is_some() {
                    Mark::Diff
                } else if tab.spec.doc.is_some() {
                    Mark::Document
                } else if tab.spec.graph.is_some() {
                    Mark::Graph
                } else if tab.spec.file.is_some() {
                    Mark::File
                } else {
                    Mark::Terminal(area.kind(terminal))
                };
                let handle = area.terminal(terminal);
                let exit = handle.as_ref().and_then(|h| h.exit_status());
                let (label, folder, mut tip) = match mark {
                    Mark::Terminal(kind) => {
                        let folder = area
                            .header(terminal)
                            .and_then(|h| h.folder.clone())
                            .or_else(|| handle.and_then(|h| h.spec().cwd.clone()));
                        let ticket = area.session_label(terminal).filter(|s| *s != "Scratch");
                        let short = folder.as_ref().map(|f| short_folder(f, home.as_deref()));
                        let tip = terminal_tip(kind, &title, ticket, short.as_deref());
                        (String::new(), folder, tip)
                    }
                    _ => {
                        // The dot of the tab's title is the badge here, and words.
                        let name = title.strip_prefix("\u{25cf} ").filter(|_| unsaved);
                        let name = name.map_or_else(|| title.clone(), str::to_owned);
                        (name.clone(), None, name)
                    }
                };
                let warnings = area
                    .session_in(terminal)
                    .map_or(0, |s| area.unseen_warnings(&s.id).len());
                let waiting = area.waiting_for(terminal);
                let idle = area.idle_alerting(terminal);
                for words in mark_words(waiting, warnings, idle, unsaved) {
                    tip = format!("{tip} \u{b7} {words}");
                }
                let browser = area
                    .has_browser(terminal)
                    .then(|| area.browser_panel(terminal).is_some());
                if browser.is_some() {
                    tip = format!("{tip} \u{b7} {BROWSER_WORDS}");
                }
                if at != self.window {
                    tip = format!("{tip} \u{b7} in {}", TerminalArea::window_label(at));
                }
                let account = area.account_mark(terminal, cx.theme().mode.is_dark());
                let edge = account.as_ref().and_then(|a| a.0);
                if let Some((_, name)) = account {
                    tip = format!("{tip} \u{b7} {name}");
                }
                Some(Entry {
                    terminal,
                    number,
                    focused: focused == Some(terminal),
                    shown,
                    exit,
                    mark,
                    folder,
                    label: label.into(),
                    tip: tip.into(),
                    browser,
                    warnings,
                    waiting,
                    idle,
                    unsaved,
                    edge,
                    vitals: match mark {
                        Mark::Terminal(Launch::Claude) => area
                            .session_in(terminal)
                            .map(|s| vitals_of(area, s))
                            .unwrap_or_default(),
                        _ => (None, None),
                    },
                    card: match mark {
                        Mark::Terminal(Launch::Claude) => {
                            area.session_in(terminal).map(|s| s.id.clone())
                        }
                        _ => None,
                    },
                })
            })
            .collect()
    }

    /// The terminals whose entry has a card button (tests).
    #[cfg(test)]
    pub fn card_terminals(&self, cx: &Context<Self>) -> Vec<TerminalId> {
        self.entries(cx)
            .into_iter()
            .filter(|e| e.card.is_some())
            .map(|e| e.terminal)
            .collect()
    }

    /// The terminals whose entry is marked as waiting (tests).
    #[cfg(test)]
    pub fn waiting_terminals(&self, cx: &Context<Self>) -> Vec<TerminalId> {
        self.entries(cx)
            .into_iter()
            .filter(|e| e.waiting.is_some())
            .map(|e| e.terminal)
            .collect()
    }

    /// An entry's tooltip and accessible name, and whether it shows the unsaved dot (tests).
    #[cfg(test)]
    pub fn entry_words(
        &self,
        terminal: TerminalId,
        cx: &Context<Self>,
    ) -> Option<(String, String, bool)> {
        let e = self
            .entries(cx)
            .into_iter()
            .find(|e| e.terminal == terminal)?;
        let marks = mark_words(e.waiting, e.warnings, e.idle, e.unsaved);
        let name = accessible_name(&e.label, e.exit, e.browser.is_some(), &marks);
        let dot = badge(e.waiting.is_some(), e.warnings, e.idle, e.unsaved) == Some(Badge::Unsaved);
        Some((e.tip.to_string(), name, dot))
    }

    /// Whether a popover is open (tests).
    #[cfg(test)]
    pub fn popover_open(&self) -> bool {
        self.popover.is_some()
    }

    /// Where an entry's menu gets the keyboard from (tests).
    #[cfg(test)]
    pub fn entry_focus(&self, terminal: TerminalId) -> Option<FocusHandle> {
        self.focus.get(&terminal).cloned()
    }

    /// The terminal whose menu is open, and the focused item's place in it (tests).
    #[cfg(test)]
    pub fn entry_menu(&self, window: &Window) -> Option<(TerminalId, Option<usize>)> {
        match self.popover {
            Some(Popover::Entry(terminal, _)) => Some((
                terminal,
                self.item_focus.iter().position(|f| f.is_focused(window)),
            )),
            _ => None,
        }
    }

    /// One tab. A click or Enter shows it, a middle click closes it, a right click, the menu key
    /// or Shift+F10 opens its menu, and it drags onto a pane or out of the window.
    ///
    /// At `.map(|d| match mark`: Claude is round, a shell square: told apart without colour too.
    ///
    /// At `.border_1()`: Focused: the accent. In front of another pane: outlined. Hidden: bare.
    ///
    /// At `.tooltip(move |window, cx|`: Worded when it shows, so the time is current.
    ///
    /// At `.on_drag(drag, DragTab::ghost)`: Onto a pane to split or move, or out of the window.
    ///
    /// At `.on_mouse_down(MouseButton::Left, |_: …`: The click must not move the focus to the bar.
    ///
    /// At `.on_click(cx.listener(move |this, _, _, cx|`: On release, so that dragging an entry does
    /// not first move its tab.
    fn render_entry(&self, entry: Entry, cx: &mut Context<Self>) -> AnyElement {
        let Entry {
            terminal,
            number,
            focused,
            shown,
            exit,
            mark,
            folder: _,
            label,
            tip,
            vitals,
            browser,
            warnings,
            card,
            waiting,
            idle,
            unsaved,
            edge,
        } = entry;
        let theme = cx.theme().clone();
        let hover = theme.border;
        let ring = theme.ring;
        let area = self.area.clone();
        let id = self.window;
        let key = format!("bar-tab-{}", terminal.0);
        let group = SharedString::from(key.clone());
        let drag = DragTab::new(
            terminal,
            match mark {
                Mark::Terminal(kind) => entry_name(kind, number).into(),
                _ => label.clone(),
            },
        );
        let count = self.pulses.count(&key);
        let file_icon = |path: &'static str| {
            Icon::empty()
                .path(path)
                .small()
                .text_color(theme.muted_foreground)
                .into_any_element()
        };
        let mark_icon = match mark {
            Mark::Terminal(kind) => {
                kind_icon(terminal, "bar-kind", kind, &theme).into_any_element()
            }
            Mark::File => file_icon("icons/file.svg"),
            Mark::Diff => file_icon("icons/diff.svg"),
            Mark::Document => file_icon("icons/book-open.svg"),
            Mark::Graph => file_icon("icons/network.svg"),
        };
        let base = match mark {
            Mark::Terminal(kind) => entry_name(kind, number),
            _ => label.to_string(),
        };
        let accessible: SharedString = accessible_name(
            &base,
            exit,
            browser.is_some(),
            &mark_words(waiting, warnings, idle, unsaved),
        )
        .into();
        let badge = badge(waiting.is_some(), warnings, idle, unsaved);
        #[cfg(test)]
        let badge = self.forced_marks.get(&terminal).copied().or(badge);
        let badge = badge.map(|badge| {
            let icon = |path: &'static str, color| {
                Icon::empty()
                    .path(path)
                    .xsmall()
                    .text_color(color)
                    .into_any_element()
            };
            let mark = match badge {
                Badge::Waiting => icon("icons/hand.svg", crate::tokens::waiting(theme.is_dark())),
                Badge::Warning => icon("icons/triangle-alert.svg", theme.warning),
                Badge::Idle => icon("icons/clock.svg", theme.muted_foreground),
                Badge::Unsaved => div()
                    .size(px(8.0))
                    .rounded_full()
                    .bg(theme.foreground)
                    .into_any_element(),
            };
            mark
        });
        let row = div()
            .id(group.clone())
            .when_some(self.focus.get(&terminal), |d, f| d.track_focus(f))
            .role(gpui::accesskit::Role::Button)
            .aria_label(accessible)
            .aria_selected(focused)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w_full()
            .h(HIT_TARGET)
            .gap(PLACE_GAP)
            .map(|d| match mark {
                Mark::Terminal(Launch::Claude) => d.rounded_full(),
                Mark::Terminal(Launch::Shell) => d.rounded(radius::SM),
                _ => d.rounded(radius::MD),
            })
            .border_1()
            .border_color(if focused {
                theme.primary
            } else if shown {
                theme.border
            } else {
                gpui::transparent_black()
            })
            .when(focused, |d| d.bg(theme.list_active))
            .when(!focused && shown, |d| d.bg(theme.popover))
            .when(!shown || exit.is_some(), |d| {
                d.text_color(theme.muted_foreground)
            })
            .text_size(text::SMALL)
            .cursor_pointer()
            .hover(move |d| d.bg(hover))
            .focus_visible(move |d| d.border_color(ring))
            .tooltip(move |window, cx| {
                let (clock, context) = vitals;
                let tip = match vitals_line(clock, context, OffsetDateTime::now_utc()) {
                    Some(line) => format!("{tip}\n{line}").into(),
                    None => tip.clone(),
                };
                Tooltip::new(tip).build(window, cx)
            })
            .on_drag(drag, DragTab::ghost)
            .on_mouse_down(MouseButton::Left, |_: &MouseDownEvent, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_mouse_down(MouseButton::Middle, {
                let area = area.clone();
                move |_: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    area.update(cx, |a, acx| a.close_tab(terminal, acx));
                }
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.pulses.fire(key.clone());
                this.area
                    .update(cx, |a, acx| a.show_numbered(id, terminal, acx));
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    let at = Some(ev.position);
                    this.open_menu(Popover::Entry(terminal, at), window, cx);
                }),
            )
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                if is_menu_key(&ev.keystroke) {
                    cx.stop_propagation();
                    this.open_menu(Popover::Entry(terminal, None), window, cx);
                } else if ev.keystroke.key == "escape"
                    && let Some(back) = this.came_from.take()
                {
                    cx.stop_propagation();
                    window.focus(&back, cx);
                }
            }))
            .child(place(terminal, 0, KIND_PLACE).child(mark_icon))
            .child(place(terminal, 1, NUMBER_PLACE).children(number.map(|n| {
                div()
                    .flex_none()
                    .font_family(theme.mono_font_family.clone())
                    .font_weight(gpui::FontWeight::BOLD)
                    .when(struck(exit), |d| d.line_through())
                    .child(n.to_string())
            })))
            .child(place(terminal, 2, MARK_PLACE).children(badge))
            .children(pulse("bar-pulse-tab", count, theme.foreground))
            .children(edge.map(|colour| {
                div()
                    .absolute()
                    .left_0()
                    .top(px(4.0))
                    .bottom(px(4.0))
                    .w(px(3.0))
                    .bg(colour)
            }));
        #[cfg(test)]
        let row = row.child(
            gpui::canvas(
                move |bounds, _, _| {
                    rows::BOUNDS.with_borrow_mut(|r| r.insert(terminal, bounds));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top(px(-1.0))
            .right(px(-1.0))
            .bottom(px(-1.0))
            .left(px(-1.0)),
        );
        let menu = match self.popover {
            Some(Popover::Entry(open, _)) if open == terminal => {
                let taken = self.area.read(cx).ghost_of(terminal).is_some();
                let actions = actions(card.is_some(), browser.is_some(), taken);
                let items: Vec<AnyElement> = actions
                    .iter()
                    .enumerate()
                    .map(|(index, &action)| {
                        let selected = action == Action::Browser && browser == Some(true);
                        self.menu_item(
                            index,
                            action.name(),
                            selected,
                            move |this, window, cx| {
                                this.act(action, terminal, shown, window, cx);
                            },
                            cx,
                        )
                    })
                    .collect();
                let content = div().flex().flex_col().min_w(px(140.0)).children(items);
                Some(self.render_popover(content.into_any_element(), actions.len(), cx))
            }
            _ => None,
        };
        div()
            .relative()
            .flex_none()
            .w_full()
            .child(row)
            .children(menu)
            .into_any_element()
    }

    /// The heading over the Sessions of one folder.
    fn render_heading(&self, folder: &Path, all: &[&Path], cx: &mut Context<Self>) -> AnyElement {
        let (name, tip, label) = heading(folder, all);
        let tip = SharedString::from(tip);
        div()
            .id(SharedString::from(format!(
                "bar-folder-{}",
                folder.display()
            )))
            .role(gpui::accesskit::Role::Heading)
            .aria_label(label)
            .flex_none()
            .w_full()
            .truncate()
            .text_size(text::CAPTION)
            .text_color(cx.theme().muted_foreground)
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .child(name)
            .into_any_element()
    }
}

/// The origin of a panel opened by a card button of the bar.
pub(crate) const SESSION_CARD: &str = "session-card";

impl Render for SessionBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The keyboard left the bar by another way than Esc: there is nothing to go back to.
        if !self.focus.values().any(|f| f.is_focused(window)) && !self.popover_has_focus(window, cx)
        {
            self.came_from = None;
        }
        let starting = self.area.read(cx).starting();
        let entries = self.entries(cx);
        self.focus
            .retain(|terminal, _| entries.iter().any(|e| e.terminal == *terminal));
        for entry in &entries {
            self.focus
                .entry(entry.terminal)
                .or_insert_with(|| cx.focus_handle().tab_stop(true));
        }
        if let Some(Popover::Entry(open, _)) = self.popover
            && !self.focus.contains_key(&open)
        {
            self.popover = None;
        }
        let tabs: Vec<(bool, Option<&Path>)> = entries
            .iter()
            .map(|e| (matches!(e.mark, Mark::Terminal(_)), e.folder.as_deref()))
            .collect();
        let groups = grouped(&tabs);
        let folders: Vec<&Path> = groups.iter().filter_map(|g| g.folder.as_deref()).collect();
        let mut list = div()
            .id("bar-sessions")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .gap(space::XS)
            .overflow_y_scroll();
        let mut entries: Vec<Option<Entry>> = entries.into_iter().map(Some).collect();
        for group in &groups {
            if let Some(folder) = group.folder.as_deref() {
                list = list.child(self.render_heading(folder, &folders, cx));
            }
            for &member in &group.members {
                if let Some(entry) = entries[member].take() {
                    list = list.child(self.render_entry(entry, cx));
                }
            }
        }
        if starting > 0 {
            list = list.child(busy_after(
                div()
                    .flex()
                    .flex_none()
                    .justify_center()
                    .h(HIT_TARGET)
                    .child("\u{2026}"),
                "bar-busy",
            ));
        }
        let side = side_of(&self.area, cx);
        div()
            .key_context("SessionBar")
            .on_action(cx.listener(|this, go: &GoToSession, _, cx| {
                this.area.update(cx, |a, acx| a.go_to_session(go.0, acx));
            }))
            .flex()
            .flex_none()
            .flex_col()
            .gap(space::XS)
            .w(px(WIDTH))
            .h_full()
            .p(space::XS)
            .map(|d| match side {
                Side::Left => d.pr(space::XS - px(1.0)).border_r_1(),
                Side::Right => d.pl(space::XS - px(1.0)).border_l_1(),
            })
            .bg(cx.theme().sidebar)
            .border_color(cx.theme().border)
            .child(self.render_buttons(cx))
            .child(div().flex_none().w_full().h(px(1.0)).bg(cx.theme().border))
            .child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_terminal_takes_the_lowest_free_number() {
        let mut n = Numbers::default();
        let (a, b, c) = (TerminalId(7), TerminalId(3), TerminalId(9));
        assert_eq!((n.assign(a), n.assign(b), n.assign(a)), (1, 2, 1));
        assert_eq!(n.assign(c), 3);
        n.remove(b);
        assert_eq!(n.get(b), None);
        let d = TerminalId(11);
        assert_eq!(n.assign(d), 2);
        assert_eq!(n.list(), [(1, a), (2, d), (3, c)]);
        for i in 20..27 {
            n.assign(TerminalId(i));
        }
        assert_eq!(n.get(TerminalId(26)), Some(10));
    }

    #[test]
    fn restored_terminals_keep_their_number_when_it_is_free() {
        let mut n = Numbers::default();
        let (open, a, b, c) = (TerminalId(1), TerminalId(2), TerminalId(3), TerminalId(4));
        for t in [open, a, b, c] {
            n.assign(t);
        }
        n.restore(&[
            (a, Some(5)),
            (b, Some(1)),
            (c, None),
            (TerminalId(99), Some(2)),
        ]);
        assert_eq!(n.list(), [(1, open), (2, b), (3, c), (5, a)]);
    }

    /// At `assert_eq!(kind_of(true, shell, false), …`: `claude` typed into a shell, and gone again.
    ///
    /// At `assert_eq!(kind_of(true, Starting, false), …`: Started by Kiln: marked at once, a shell
    /// when it exits, Claude when typed again.
    ///
    /// At `assert_eq!(kind_of(false, Running, true), …`: A dead terminal runs nothing.
    #[test]
    fn a_terminal_is_claude_only_while_claude_runs_or_is_being_typed() {
        use AgentPhase::{Exited, Running, Starting};
        let shell = AgentPhase::None;
        assert_eq!(kind_of(true, shell, false), Launch::Shell);
        assert_eq!(kind_of(true, shell, true), Launch::Claude);
        assert_eq!(kind_of(true, Starting, false), Launch::Claude);
        assert_eq!(kind_of(true, Running, false), Launch::Claude);
        assert_eq!(kind_of(true, Exited, false), Launch::Shell);
        assert_eq!(kind_of(true, Exited, true), Launch::Claude);
        assert_eq!(kind_of(false, Running, true), Launch::Shell);
    }

    #[test]
    fn a_terminal_entry_is_named_by_kind_and_number() {
        assert_eq!(entry_name(Launch::Claude, Some(3)), "Claude 3");
        assert_eq!(entry_name(Launch::Shell, Some(2)), "Shell 2");
        assert_eq!(entry_name(Launch::Shell, None), "Shell");
    }

    #[test]
    fn the_buttons_say_how_to_open_the_box() {
        assert_eq!(
            button_tip(Launch::Claude),
            "Claude. Right-click or hold for folder and account"
        );
        assert_eq!(
            button_tip(Launch::Shell),
            "Shell. Right-click or hold for folder and account"
        );
    }

    #[test]
    fn the_bar_is_as_wide_as_its_two_buttons() {
        assert_eq!(px(WIDTH), HIT_TARGET * 2.0 + space::XS * 3.0);
    }

    #[test]
    fn the_most_urgent_mark_is_the_badge_and_the_words_keep_that_order() {
        assert_eq!(badge(true, 2, true, true), Some(Badge::Waiting));
        assert_eq!(badge(false, 2, true, false), Some(Badge::Warning));
        assert_eq!(badge(false, 0, true, false), Some(Badge::Idle));
        assert_eq!(badge(false, 0, false, true), Some(Badge::Unsaved));
        assert_eq!(badge(false, 0, false, false), None);
        assert_eq!(mark_words(None, 0, false, true), [UNSAVED_WORDS]);
        assert_eq!(
            mark_words(Some(WaitingFor::Answer), 2, true, false),
            [
                WaitingFor::Answer.words().to_owned(),
                warnings_model::count_tip(2),
                IDLE_WORDS.to_owned(),
            ]
        );
    }

    #[test]
    fn an_accessible_name_says_all_the_icon_leaves_out() {
        assert_eq!(
            accessible_name("Claude 1", None, false, &[]),
            "Claude 1",
            "nothing to add"
        );
        assert_eq!(
            accessible_name("Shell 2", Some(1), true, &mark_words(None, 0, true, false)),
            "Shell 2, exited 1, no message for a while, has a browser page"
        );
    }

    #[test]
    fn an_exited_terminal_has_its_number_struck_through() {
        assert!(struck(Some(0)), "a clean exit too");
        assert!(struck(Some(1)));
        assert!(!struck(None), "a running one, hidden or shown");
    }

    #[test]
    fn the_menu_offers_what_the_entry_has_and_close() {
        use Action::{Browser, Card, Close, GiveBack};
        assert_eq!(actions(true, true, true), [Card, Browser, GiveBack, Close]);
        assert_eq!(actions(false, true, false), [Browser, Close]);
        assert_eq!(actions(false, false, false), [Close]);
    }

    #[test]
    fn the_menu_key_and_shift_f10_open_a_menu() {
        let key = |k: &'static str| Keystroke::parse(k).expect("keystroke");
        assert!(is_menu_key(&key("menu")));
        assert!(is_menu_key(&key("shift-f10")));
        assert!(!is_menu_key(&key("f10")));
        assert!(!is_menu_key(&key("ctrl-shift-f10")));
        assert!(!is_menu_key(&key("enter")));
    }

    #[test]
    fn sessions_group_by_folder_in_the_order_of_their_first_and_other_tabs_come_last() {
        let (a, b) = (Path::new("x/a"), Path::new("x/b"));
        let tabs = [
            (true, Some(b)),
            (false, None),
            (true, Some(a)),
            (true, None),
            (true, Some(b)),
        ];
        let group = |folder: Option<&Path>, members: &[usize]| Group {
            folder: folder.map(Path::to_path_buf),
            members: members.to_vec(),
        };
        assert_eq!(
            grouped(&tabs),
            [
                group(None, &[3]),
                group(Some(b), &[0, 4]),
                group(Some(a), &[2]),
                group(None, &[1]),
            ]
        );
    }

    #[test]
    fn a_heading_names_the_parent_only_when_two_folders_share_a_name() {
        let (one, two, lone) = (
            Path::new("work/app"),
            Path::new("play/app"),
            Path::new("work/kiln"),
        );
        let all = [one, two, lone];
        let (name, tip, label) = heading(one, &all);
        assert_eq!(
            (name.as_str(), label.as_str()),
            ("app", "app in work"),
            "the parent is told"
        );
        assert_eq!(tip, format!("app in work\n{}", one.display()));
        assert_eq!(
            heading(lone, &all),
            (
                "kiln".to_owned(),
                lone.display().to_string(),
                "kiln".to_owned()
            )
        );
    }

    #[test]
    fn a_terminal_tooltip_has_kind_title_ticket_and_folder() {
        assert_eq!(
            terminal_tip(
                Launch::Claude,
                "Fix a",
                Some("kiln-12"),
                Some("~/code/kiln")
            ),
            "Claude: Fix a \u{b7} kiln-12 \u{b7} ~/code/kiln"
        );
        assert_eq!(terminal_tip(Launch::Shell, "zsh", None, None), "Shell: zsh");
    }

    #[test]
    fn bar_buttons_are_smaller_and_the_hit_target_stays_28() {
        assert_eq!(HIT_TARGET, px(28.0));
        assert_eq!(BUTTON_HEIGHT, px(24.0));
        assert!(BUTTON_WIDTH >= HIT_TARGET);
        assert_eq!((SHELL_ICON, SPARK_ICON), (px(14.0), px(18.0)));
    }

    #[test]
    fn a_session_starts_in_the_current_folder_else_the_workspace_root() {
        let root = Path::new("root");
        let here = std::env::temp_dir();
        assert_eq!(start_folder(Some(here.clone()), root), here);
        assert_eq!(start_folder(Some(here.join("gone")), root), root);
        assert_eq!(start_folder(None, root), root);
    }
}
