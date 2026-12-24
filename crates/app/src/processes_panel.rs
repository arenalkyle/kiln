//! What the Sessions left running (38.2): the list behind the status bar's `2 running` and its
//! **Stop**. It grows out of the status bar, which owns it ([`crate::ticker`]); one panel at a
//! time. [`Running`] is the state all windows share: the terminal area owns it, reads the
//! processes with its poll ([`scan`]) and stops one only when asked to.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use gpui::{
    AnyElement, Context, Entity, FocusHandle, IntoElement, MouseDownEvent, Pixels, Point, Render,
    SharedString, Window, div, prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme, Disableable, Sizable, Theme};
use kiln_core::processes::{Left, ProcessWatch};
use kiln_core::result::format_duration;
use kiln_core::terminal::{TerminalId, TerminalService};
use kiln_core::windows::WindowId;

use crate::cards_panel::ClosePanel;
use crate::motion::pulse;
use crate::terminal_area::TerminalArea;
use crate::tokens::{HIT_TARGET, radius, space, text};

pub const PROCESSES_WIDTH: f32 = 560.0;
/// Width of the column with the Session's number.
const SESSION: f32 = 72.0;

/// One entry across polls: its terminal, topmost process and start time.
pub type Key = (TerminalId, u32, SystemTime);

/// What the list reads of an entry: a [`Left`], or a stand-in in the tests (only the process
/// watch can make a [`Left`]).
pub trait Entry: Clone + PartialEq {
    fn key(&self) -> Key;
    fn closed(&self) -> bool;
    fn command(&self) -> &str;
    fn folder(&self) -> Option<&Path>;
    fn ports(&self) -> &[u16];
}

impl Entry for Left {
    fn key(&self) -> Key {
        (self.terminal, self.pid, self.started)
    }

    fn closed(&self) -> bool {
        self.closed
    }

    fn command(&self) -> &str {
        &self.command
    }

    fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    fn ports(&self) -> &[u16] {
        &self.ports
    }
}

/// Where a **Stop** the user pressed stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    Stopping,
    /// It ended: the row pulses and goes. The number tells one pulse from another.
    Stopped(u64),
    Failed(String),
}

/// The process watch, shared with the threads that read the processes.
#[derive(Default)]
pub struct Watch {
    watch: Option<ProcessWatch>,
    scans: u64,
}

/// What one reading of the processes found; a later one has a higher `number`.
pub struct Scan<E = Left> {
    number: u64,
    list: Vec<E>,
}

/// Reads what is left running. Reads the process list and may start a program: call it off the
/// UI thread.
pub fn scan(
    watch: &Mutex<Watch>,
    agent_command: &str,
    ports: bool,
    terminals: &TerminalService,
) -> Scan {
    let mut shared = watch.lock().unwrap_or_else(PoisonError::into_inner);
    let watch = shared
        .watch
        .get_or_insert_with(|| ProcessWatch::new(agent_command));
    watch.set_agent_command(agent_command);
    watch.show_ports(ports);
    let list = watch.update(terminals);
    shared.scans += 1;
    Scan {
        number: shared.scans,
        list,
    }
}

pub struct Running<E = Left> {
    pub watch: Arc<Mutex<Watch>>,
    list: Vec<E>,
    applied: u64,
    /// The entries the user pressed **Stop** on, as they were then.
    stops: Vec<(E, Stop)>,
    stopped: u64,
    /// What names closed terminals, whose processes may still run. Their numbers are free.
    closed: HashMap<TerminalId, String>,
    /// The windows that have the list open: ports are read only then.
    wanted: HashSet<WindowId>,
    /// Entries that were stopped: a reading begun before the stop does not bring one back.
    gone: HashSet<Key>,
}

impl<E> Default for Running<E> {
    fn default() -> Self {
        Self {
            watch: Arc::default(),
            list: Vec::new(),
            applied: 0,
            stops: Vec::new(),
            stopped: 0,
            closed: HashMap::new(),
            wanted: HashSet::new(),
            gone: HashSet::new(),
        }
    }
}

impl<E: Entry> Running<E> {
    /// Every entry to show, those just stopped among them.
    pub fn entries(&self) -> Vec<(&E, Option<&Stop>)> {
        let state = |key: Key| {
            self.stops
                .iter()
                .find(|(l, _)| l.key() == key)
                .map(|(_, s)| s)
        };
        let listed: HashSet<Key> = self.list.iter().map(E::key).collect();
        self.list
            .iter()
            .map(|l| (l, state(l.key())))
            .chain(
                self.stops
                    .iter()
                    .filter(|(l, _)| !listed.contains(&l.key()))
                    .map(|(l, s)| (l, Some(s))),
            )
            .collect()
    }

    pub fn count(&self) -> usize {
        self.entries().len()
    }

    /// Takes a reading in, unless a later one already was. True when something changed.
    pub fn apply(&mut self, mut scan: Scan<E>) -> bool {
        if scan.number < self.applied {
            return false;
        }
        self.applied = scan.number;
        scan.list.retain(|l| !self.gone.contains(&l.key()));
        let changed = self.list != scan.list;
        self.list = scan.list;
        let listed: HashSet<Key> = self.list.iter().map(E::key).collect();
        self.stops
            .retain(|(l, s)| !matches!(s, Stop::Failed(_)) || listed.contains(&l.key()));
        changed
    }

    /// Marks the entry as stopping and returns it to be stopped; `None` when it is gone or
    /// already being stopped.
    pub fn begin_stop(&mut self, key: Key) -> Option<E> {
        let left = self.list.iter().find(|l| l.key() == key)?.clone();
        if self
            .stops
            .iter()
            .any(|(l, s)| l.key() == key && !matches!(s, Stop::Failed(_)))
        {
            return None;
        }
        self.stops.retain(|(l, _)| l.key() != key);
        self.stops.push((left.clone(), Stop::Stopping));
        Some(left)
    }

    pub fn end_stop(&mut self, key: Key, result: Result<(), String>) {
        if let Some((_, state)) = self.stops.iter_mut().find(|(l, _)| l.key() == key) {
            *state = match result {
                Ok(()) => {
                    self.gone.insert(key);
                    self.stopped += 1;
                    Stop::Stopped(self.stopped)
                }
                Err(why) => Stop::Failed(why),
            };
        }
    }

    /// Removes a stopped entry once it has pulsed.
    pub fn remove(&mut self, key: Key) {
        self.stops.retain(|(l, _)| l.key() != key);
        self.list.retain(|l| l.key() != key);
    }

    /// A terminal closed: what it leaves running is still told whose it was.
    pub fn terminal_closed(&mut self, terminal: TerminalId, name: String) {
        self.closed.insert(terminal, name);
    }

    pub fn closed_name(&self, terminal: TerminalId) -> Option<&str> {
        self.closed.get(&terminal).map(String::as_str)
    }

    /// True when `window` was not already counted as it now is.
    pub fn want_ports(&mut self, window: WindowId, on: bool) -> bool {
        if on {
            self.wanted.insert(window)
        } else {
            self.wanted.remove(&window)
        }
    }

    pub fn ports_wanted(&self) -> bool {
        !self.wanted.is_empty()
    }
}

/// The status bar button's words; `None` when nothing runs.
pub fn button_label(count: usize) -> Option<String> {
    (count > 0).then(|| format!("{count} running"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub key: Key,
    pub session: Option<u32>,
    pub command: String,
    pub folder: Option<PathBuf>,
    pub age: String,
    pub closed: bool,
    pub ports: Vec<u16>,
    pub stop: Option<Stop>,
}

/// The list: those whose terminal is closed first, then by Session and age.
pub fn rows<E: Entry>(
    entries: &[(&E, Option<&Stop>)],
    number: impl Fn(TerminalId) -> Option<u32>,
    now: SystemTime,
) -> Vec<Row> {
    let mut rows: Vec<Row> = entries
        .iter()
        .map(|(entry, stop)| {
            let key @ (terminal, _, started) = entry.key();
            Row {
                key,
                session: number(terminal),
                command: entry.command().to_owned(),
                folder: entry.folder().map(Path::to_owned),
                age: format_duration(now.duration_since(started).unwrap_or_default().as_secs()),
                closed: entry.closed(),
                ports: entry.ports().to_vec(),
                stop: stop.cloned(),
            }
        })
        .collect();
    rows.sort_by_key(|r| (!r.closed, r.session, r.key.2, r.key.1));
    rows
}

pub struct ProcessesPanel {
    area: Entity<TerminalArea>,
    window: WindowId,
    open: bool,
    focus: FocusHandle,
    prior: Option<FocusHandle>,
    /// Whether a point is on what opens the panel, which closes it by itself.
    on_opener: Box<dyn Fn(Point<Pixels>) -> bool>,
    /// Where each **Stop** was last painted.
    #[cfg(test)]
    stops: std::rc::Rc<std::cell::RefCell<HashMap<Key, gpui::Bounds<Pixels>>>>,
}

impl ProcessesPanel {
    pub fn new(
        area: Entity<TerminalArea>,
        id: WindowId,
        on_opener: Box<dyn Fn(Point<Pixels>) -> bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_in(&area, window, |this, area, window, cx| {
            let area = area.read(cx);
            if this.open {
                if area.cards_open() && area.cards_window() == this.window {
                    this.shut(cx);
                } else if area.left_running().count() == 0 {
                    this.dismiss(window, cx);
                }
            }
            cx.notify();
        })
        .detach();
        cx.on_release(|this, cx| {
            let id = this.window;
            this.area.update(cx, |a, acx| a.want_ports(id, false, acx));
        })
        .detach();
        Self {
            area,
            window: id,
            open: false,
            focus: cx.focus_handle(),
            prior: None,
            on_opener,
            #[cfg(test)]
            stops: std::rc::Rc::default(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// A click on what opens it: opens it, or collapses it back.
    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            return self.dismiss(window, cx);
        }
        let id = self.window;
        self.open = true;
        self.prior = window.focused(cx);
        window.focus(&self.focus, cx);
        self.area.update(cx, |a, acx| {
            if a.cards_open() && a.cards_window() == id {
                a.set_cards_open(false, acx);
            }
            a.want_ports(id, true, acx);
        });
        cx.notify();
    }

    /// Closes on Esc or a second click: the keyboard goes back where it was.
    pub fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(prior) = self.prior.take() {
            window.focus(&prior, cx);
        }
        self.shut(cx);
    }

    fn shut(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        let id = self.window;
        self.area.update(cx, |a, acx| a.want_ports(id, false, acx));
        cx.notify();
    }

    /// The rows as they are now.
    pub fn rows(&self, cx: &gpui::App) -> Vec<Row> {
        let area = self.area.read(cx);
        rows(
            &area.left_running().entries(),
            |terminal| area.numbers().get(terminal),
            SystemTime::now(),
        )
    }

    #[cfg(test)]
    pub fn painted_stop(&self, key: Key) -> Option<gpui::Bounds<Pixels>> {
        self.stops.borrow().get(&key).copied()
    }

    fn line(&self, i: usize, row: Row, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let muted = theme.muted_foreground;
        let key = row.key;
        let (terminal, pid, started) = key;
        let id = format!("{}-{pid}-{started:?}", terminal.0);
        let session = row.session.map_or_else(
            || {
                let ended = self.area.read(cx).left_running().closed_name(terminal);
                ended.unwrap_or("Session").to_owned()
            },
            |n| format!("Session {n}"),
        );
        let command = SharedString::from(row.command);
        let full = command.clone();
        let folder = row.folder.map(|f| {
            let name = f.file_name().unwrap_or(f.as_os_str());
            let name = SharedString::from(name.to_string_lossy().into_owned());
            let path = SharedString::from(f.display().to_string());
            div()
                .id(("process-folder", i))
                .min_w_0()
                .truncate()
                .tooltip(move |window, cx| Tooltip::new(path.clone()).build(window, cx))
                .child(name)
        });
        let ports = row.ports.into_iter().map(|port| {
            Button::new(SharedString::from(format!("process-port-{id}-{port}")))
                .link()
                .small()
                .h(HIT_TARGET)
                .label(format!(":{port}"))
                .tooltip(format!("Open http://localhost:{port}"))
                .on_click(move |_, _, cx| cx.open_url(&format!("http://localhost:{port}")))
        });
        let busy = matches!(row.stop, Some(Stop::Stopping | Stop::Stopped(_)));
        let stop = Button::new(SharedString::from(format!("process-stop-{id}")))
            .outline()
            .small()
            .h(HIT_TARGET)
            .label(if busy { "Stopping" } else { "Stop" })
            .disabled(busy)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.area.update(cx, |a, acx| a.stop_process(key, acx));
            }));
        let stop = div().relative().flex_none().ml(space::MD).child(stop);
        #[cfg(test)]
        let stop = {
            let stops = self.stops.clone();
            stop.child(
                gpui::canvas(
                    move |b, _, _| {
                        stops.borrow_mut().insert(key, b);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
        };
        let failed = match &row.stop {
            Some(Stop::Failed(why)) => Some(SharedString::from(why.clone())),
            _ => None,
        };
        let stopped = match row.stop {
            Some(Stop::Stopped(n)) => n,
            _ => 0,
        };
        div()
            .relative()
            .flex()
            .items_center()
            .gap(space::SM)
            .py(space::XS)
            .rounded(radius::MD)
            .child(div().flex_none().w(px(SESSION)).child(session))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .id(("process-command", i))
                            .truncate()
                            .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                            .child(command),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(space::SM)
                            .text_color(muted)
                            .children(folder)
                            .child(div().flex_none().child(row.age))
                            .when(row.closed, |d| {
                                d.child(div().flex_none().child("terminal closed"))
                            }),
                    )
                    .children(failed.map(|why| div().text_color(theme.danger).child(why))),
            )
            .children(ports)
            .child(stop)
            .children(pulse("process-stopped", stopped, theme.primary))
            .into_any_element()
    }
}

impl Render for ProcessesPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let rows = self.rows(cx);
        let body: Vec<AnyElement> = rows
            .into_iter()
            .enumerate()
            .map(|(i, row)| self.line(i, row, &theme, cx))
            .collect();

        div()
            .id("processes-panel")
            .key_context("KilnPanel")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &ClosePanel, window, cx| this.dismiss(window, cx)))
            .on_mouse_down_out(cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                if this.open && !(this.on_opener)(ev.position) {
                    this.dismiss(window, cx);
                }
            }))
            .occlude()
            .w(px(PROCESSES_WIDTH))
            .p(space::SM)
            .rounded(radius::LG)
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .shadow_lg()
            .text_size(text::SMALL)
            .text_color(theme.foreground)
            .child(
                div()
                    .id("processes-scroll")
                    .flex()
                    .flex_col()
                    .gap(space::XS)
                    .max_h(px(440.0))
                    .children(body)
                    .overflow_y_scrollbar(),
            )
            .child(crate::ui::paint_probe("processes-panel"))
    }
}

#[cfg(test)]
mod tests;
