//! The far-left Session bar: the Claude and Shell buttons and the list of every tab (terminals,
//! File, diff and document tabs), the only tab list there is. One number is one terminal;
//! [`Numbers`] hands them out.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, ClickEvent, Context, Entity, IntoElement, MouseButton, MouseDownEvent,
    PathPromptOptions, Render, SharedString, Subscription, Window, deferred, div, prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme, Icon, IconName, Selectable, Sizable};
use kiln_core::clock::Clock;
use kiln_core::terminal::{AgentPhase, TerminalId};
use kiln_core::time::OffsetDateTime;
use kiln_core::windows::WindowId;

use crate::cards_panel::CardsPanel;
use crate::live_card::{vitals_line, vitals_of};
use crate::motion::{IconSwap, busy_after, pulse, wipe_in};
use crate::terminal_area::TerminalArea;
use crate::terminal_header::short_folder;
use crate::terminal_window::DragTab;
use crate::tokens::{HIT_TARGET, radius, space, text};
use crate::ui::{Pulses, hit_box};
use crate::waiting::WaitingFor;
use crate::warnings_model;

const WIDTH: f32 = 176.0;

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
    }
}

/// The numbers of the open terminals: 1, 2, 3... in the order they opened, across all windows.
/// A number is not given out twice.
#[derive(Debug, Default)]
pub struct Numbers {
    last: u32,
    by_terminal: BTreeMap<TerminalId, u32>,
}

impl Numbers {
    /// The terminal's number; a new terminal gets the next one.
    pub fn assign(&mut self, terminal: TerminalId) -> u32 {
        *self.by_terminal.entry(terminal).or_insert_with(|| {
            self.last += 1;
            self.last
        })
    }

    /// Hands the numbers these terminals hold out again, lowest first, in the order given.
    pub fn reorder(&mut self, terminals: &[TerminalId]) {
        let mut numbers: Vec<u32> = terminals.iter().filter_map(|t| self.get(*t)).collect();
        numbers.sort_unstable();
        let held = terminals
            .iter()
            .filter(|t| self.by_terminal.contains_key(t));
        let order: Vec<TerminalId> = held.copied().collect();
        self.by_terminal.extend(order.into_iter().zip(numbers));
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

/// A terminal's entry name for screen readers: its kind and number, e.g. "Claude 3".
fn entry_name(kind: Launch, number: Option<u32>) -> String {
    match number {
        Some(n) => format!("{} {n}", kind.name()),
        None => kind.name().to_owned(),
    }
}

/// The idle alert in a terminal entry's tooltip and accessible name.
const IDLE_WORDS: &str = "no message for a while";

/// A terminal entry's tooltip: kind and title, then the Ticket and the folder when there are any.
fn terminal_tip(kind: Launch, title: &str, ticket: Option<&str>, folder: Option<&str>) -> String {
    let mut parts = vec![format!("{}: {title}", kind.name())];
    parts.extend(ticket.map(str::to_owned));
    parts.extend(folder.map(str::to_owned));
    parts.join(" \u{b7} ")
}

/// A typed folder path, `~/` meaning the home folder.
fn typed_folder(typed: &str) -> PathBuf {
    let typed = typed.trim();
    match (typed.strip_prefix("~/"), std::env::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(typed),
    }
}

/// The popover beside a button.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Popover {
    /// The right-click menu.
    Menu(Launch),
    /// The path is typed: there is no system folder picker.
    Typed(Launch),
}

/// What an entry's tab shows.
#[derive(Clone, Copy)]
enum Mark {
    Terminal(Launch),
    File,
    Diff,
    Document,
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
}

/// The visible Claude and Shell buttons: 24 px high, side by side, inside a 28 px hit target.
const BUTTON_HEIGHT: gpui::Pixels = px(24.0);
const BUTTON_WIDTH: gpui::Pixels = px(28.0);
/// The marks on the Claude and Shell buttons.
const SHELL_ICON: gpui::Pixels = px(14.0);
const SPARK_ICON: gpui::Pixels = px(18.0);

pub struct SessionBar {
    area: Entity<TerminalArea>,
    window: WindowId,
    /// The card panel of this window, for the card button.
    cards_panel: Entity<CardsPanel>,
    popover: Option<Popover>,
    path: Entity<InputState>,
    error: Option<String>,
    pulses: Pulses,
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
        let path = cx.new(|cx| InputState::new(window, cx).placeholder("Folder path"));
        let subs = vec![
            cx.observe(&area, |_, _, cx| cx.notify()),
            cx.subscribe_in(&path, window, |this, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.use_typed(cx);
                }
            }),
        ];
        Self {
            area,
            window: id,
            cards_panel,
            popover: None,
            path,
            error: None,
            pulses: Pulses::default(),
            _subs: subs,
        }
    }

    fn start(&mut self, launch: Launch, folder: Option<PathBuf>, cx: &mut Context<Self>) {
        self.popover = None;
        self.pulses.fire(launch.name());
        let id = self.window;
        self.area
            .update(cx, |a, acx| a.start(id, launch, folder, acx));
        cx.notify();
    }

    fn choose_folder(&mut self, launch: Launch, window: &mut Window, cx: &mut Context<Self>) {
        self.popover = None;
        self.error = None;
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Start here".into()),
        });
        cx.spawn_in(window, async move |this, cx| match rx.await {
            Ok(Ok(Some(paths))) => {
                if let Some(path) = paths.into_iter().next() {
                    let _ = this.update(cx, |this, cx| this.start(launch, Some(path), cx));
                }
            }
            Ok(Err(e)) => {
                let _ = this.update(cx, |this, cx| {
                    this.popover = Some(Popover::Typed(launch));
                    this.error = Some(format!("No folder picker, type the path instead. ({e:#})"));
                    cx.notify();
                });
            }
            Ok(Ok(None)) | Err(_) => {}
        })
        .detach();
        cx.notify();
    }

    fn use_typed(&mut self, cx: &mut Context<Self>) {
        let Some(Popover::Typed(launch)) = self.popover else {
            return;
        };
        let typed = self.path.read(cx).value().to_string();
        let folder = typed_folder(&typed);
        if folder.is_dir() {
            self.error = None;
            self.start(launch, Some(folder), cx);
        } else {
            self.error = Some(format!("\"{}\" is not a folder", typed.trim()));
            cx.notify();
        }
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
                this.start(launch, None, cx);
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
            .tooltip(move |window, cx| Tooltip::new(name).build(window, cx))
            .on_click(cx.listener(move |this, _, _, cx| this.start(launch, None, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    this.popover = Some(Popover::Menu(launch));
                    this.error = None;
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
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

    /// The two buttons side by side, and the popover of whichever was right-clicked.
    fn render_buttons(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let row = div()
            .relative()
            .flex()
            .flex_none()
            .w_full()
            .gap(space::XS)
            .child(self.render_button(Launch::Claude, cx))
            .child(self.render_button(Launch::Shell, cx));
        let content = match self.popover {
            Some(Popover::Menu(launch)) => Some(
                Button::new("bar-choose-folder")
                    .small()
                    .h(HIT_TARGET)
                    .ghost()
                    .label("Choose folder\u{2026}")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.choose_folder(launch, window, cx);
                    }))
                    .into_any_element(),
            ),
            Some(Popover::Typed(_)) => Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(space::XS)
                    .w(px(280.0))
                    .text_size(text::SMALL)
                    .children(self.error.clone())
                    .child(Input::new(&self.path))
                    .child(
                        Button::new("bar-use-path")
                            .small()
                            .h(HIT_TARGET)
                            .label("Use path")
                            .on_click(cx.listener(|this, _, _, cx| this.use_typed(cx))),
                    )
                    .into_any_element(),
            ),
            None => None,
        };
        let mut row = row;
        if let Some(content) = content {
            let popover = div()
                .id("bar-popover")
                .occlude()
                .p(space::XS)
                .rounded(radius::MD)
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.popover = None;
                    cx.notify();
                }))
                .child(content);
            row = row.child(deferred(
                div()
                    .absolute()
                    .top_0()
                    .left(px(WIDTH - 4.0))
                    .child(wipe_in("bar-popover-wipe", popover)),
            ));
        }
        row.into_any_element()
    }

    /// The tabs of every window: terminals by number, then the other tabs as they opened.
    ///
    /// At `Mark::Terminal(kind) =>`: A terminal's entry shows only its mark and number; the rest is
    /// in the tip.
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
                let number = numbers.get(terminal);
                let mark = if tab.spec.diff.is_some() {
                    Mark::Diff
                } else if tab.spec.doc.is_some() {
                    Mark::Document
                } else if tab.spec.file.is_some() {
                    Mark::File
                } else {
                    Mark::Terminal(area.kind(terminal))
                };
                let handle = area.terminal(terminal);
                let exit = handle.as_ref().and_then(|h| h.exit_status());
                let (label, mut tip) = match mark {
                    Mark::Terminal(kind) => {
                        let folder = area
                            .header(terminal)
                            .and_then(|h| h.folder.clone())
                            .or_else(|| handle.and_then(|h| h.spec().cwd.clone()));
                        let ticket = area.session_label(terminal).filter(|s| *s != "Scratch");
                        let folder = folder.map(|f| short_folder(&f, home.as_deref()));
                        let tip = terminal_tip(kind, &title, ticket, folder.as_deref());
                        (String::new(), tip)
                    }
                    _ => (title.clone(), title),
                };
                let warnings = area
                    .session_in(terminal)
                    .map_or(0, |s| area.unseen_warnings(&s.id).len());
                if warnings > 0 {
                    tip = format!("{tip} \u{b7} {}", warnings_model::count_tip(warnings));
                }
                let waiting = area.waiting_for(terminal);
                if let Some(w) = waiting {
                    tip = format!("{tip} \u{b7} {}", w.words());
                }
                let idle = area.idle_alerting(terminal);
                if idle {
                    tip = format!("{tip} \u{b7} {IDLE_WORDS}");
                }
                if at != self.window {
                    tip = format!("{tip} \u{b7} in {}", TerminalArea::window_label(at));
                }
                Some(Entry {
                    terminal,
                    number,
                    focused: focused == Some(terminal),
                    shown,
                    exit,
                    mark,
                    label: label.into(),
                    tip: tip.into(),
                    browser: area
                        .has_browser(terminal)
                        .then(|| area.browser_panel(terminal).is_some()),
                    warnings,
                    waiting,
                    idle,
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

    /// One tab. A click shows it, the `x` on hover or a middle click closes it, and it drags
    /// onto a pane or out of the window.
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
    ///
    /// At `a.show_numbered(id, terminal, acx);`: The panel is beside its terminal: bring that into
    /// view first.
    ///
    /// At `if !open || shown`: An open panel closes only if it was in view.
    ///
    /// At `hit_box()`: Closing ends the program: shown only under the pointer, and apart.
    fn render_entry(&self, entry: Entry, cx: &mut Context<Self>) -> AnyElement {
        let Entry {
            terminal,
            number,
            focused,
            shown,
            exit,
            mark,
            label,
            tip,
            vitals,
            browser,
            warnings,
            card,
            waiting,
            idle,
        } = entry;
        let theme = cx.theme().clone();
        let hover = theme.border;
        let (area, id) = (self.area.clone(), self.window);
        let background = theme.background;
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
        };
        let accessible: SharedString = match mark {
            Mark::Terminal(kind) => entry_name(kind, number).into(),
            _ => label.clone(),
        };
        let accessible: SharedString = if warnings > 0 {
            format!("{accessible}, {}", warnings_model::count_tip(warnings)).into()
        } else {
            accessible
        };
        let accessible: SharedString = match waiting {
            Some(w) => format!("{accessible}, {}", w.words()).into(),
            None => accessible,
        };
        let accessible: SharedString = if idle {
            format!("{accessible}, {IDLE_WORDS}").into()
        } else {
            accessible
        };
        let row = div()
            .id(group.clone())
            .group(group.clone())
            .role(gpui::accesskit::Role::Button)
            .aria_label(accessible)
            .aria_selected(focused)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .w_full()
            .h(HIT_TARGET)
            .gap(space::XS)
            .pl(space::SM)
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
            .child(div().flex_none().child(mark_icon))
            .children(number.map(|n| {
                div()
                    .flex_none()
                    .font_family(theme.mono_font_family.clone())
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(n.to_string())
            }))
            .children((warnings > 0).then(|| {
                div().flex_none().child(
                    Icon::empty()
                        .path("icons/triangle-alert.svg")
                        .xsmall()
                        .text_color(theme.warning),
                )
            }))
            .children(waiting.map(|_| {
                div().flex_none().child(
                    Icon::empty()
                        .path("icons/hand.svg")
                        .xsmall()
                        .text_color(crate::tokens::waiting(theme.is_dark())),
                )
            }))
            .children(idle.then(|| {
                div().flex_none().child(
                    Icon::empty()
                        .path("icons/clock.svg")
                        .xsmall()
                        .text_color(theme.muted_foreground),
                )
            }))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .children(exit.map(|code| div().flex_none().child(format!("exit {code}"))))
            .children(card.map(|session| {
                let panel = self.cards_panel.clone();
                Button::new(SharedString::from(format!("session-card-{}", terminal.0)))
                    .ghost()
                    .xsmall()
                    .h(HIT_TARGET)
                    .w(HIT_TARGET)
                    .icon(Icon::empty().path("icons/id-card.svg"))
                    .tooltip("Session card")
                    .accessibility_label("Session card")
                    .on_click(move |ev: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        let at = Some(ev.position());
                        panel.update(cx, |p, pcx| {
                            p.toggle_session(session.clone(), SESSION_CARD, at, window, pcx);
                        });
                    })
            }))
            .children(browser.map(|open| {
                let area = area.clone();
                Button::new(SharedString::from(format!("browser-{}", terminal.0)))
                    .ghost()
                    .xsmall()
                    .h(HIT_TARGET)
                    .icon(Icon::empty().path("icons/globe.svg"))
                    .tooltip("Browser")
                    .accessibility_label("Browser")
                    .selected(open)
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        area.update(cx, |a, acx| {
                            a.show_numbered(id, terminal, acx);
                            if !open || shown {
                                a.toggle_browser_panel(terminal, acx);
                            }
                        });
                    })
            }))
            .child(
                hit_box()
                    .id(SharedString::from(format!("bar-close-{}", terminal.0)))
                    .flex_none()
                    .rounded(radius::SM)
                    .invisible()
                    .group_hover(group, |d| d.visible())
                    .hover(move |d| d.bg(background))
                    .child("\u{d7}")
                    .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        area.update(cx, |a, acx| a.close_tab(terminal, acx));
                    }),
            )
            .children(pulse("bar-pulse-tab", count, theme.foreground));
        #[cfg(test)]
        let row = row.child(
            gpui::canvas(
                move |bounds, _, _| {
                    rows::BOUNDS.with_borrow_mut(|r| r.insert(terminal, bounds));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        );
        row.into_any_element()
    }
}

/// The origin of a panel opened by a card button of the bar.
pub(crate) const SESSION_CARD: &str = "session-card";

impl Render for SessionBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let starting = self.area.read(cx).starting();
        let entries = self.entries(cx);
        let mut list = div()
            .id("bar-sessions")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .gap(space::XS)
            .overflow_y_scroll();
        for entry in entries {
            list = list.child(self.render_entry(entry, cx));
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
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(space::XS)
            .w(px(WIDTH))
            .h_full()
            .p(space::XS)
            .bg(cx.theme().sidebar)
            .border_r_1()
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
    fn numbers_count_up_and_are_not_reused() {
        let mut n = Numbers::default();
        let (a, b, c) = (TerminalId(7), TerminalId(3), TerminalId(9));
        assert_eq!((n.assign(a), n.assign(b), n.assign(a)), (1, 2, 1));
        n.remove(b);
        assert_eq!(n.get(b), None);
        assert_eq!(n.assign(c), 3);
        assert_eq!(n.list(), [(1, a), (3, c)]);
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
