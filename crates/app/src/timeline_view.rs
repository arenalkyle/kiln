//! The "Timeline" section of the Ticket detail: what happened on the Ticket over all its
//! Sessions, newest first. Read from [`kiln_core::timeline`] while it is open, off the UI thread.

use std::cell::Cell;
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, ClickEvent, Context, Entity, IntoElement, Render, SharedString, Task, Window,
    canvas, div, prelude::*,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{ActiveTheme as _, Icon, IconName, IconNamed as _, Sizable as _};
use kiln_core::checks::Outcome;
use kiln_core::index::Index;
use kiln_core::layout::DiffTarget;
use kiln_core::session::{short_id, workspace_key_of};
use kiln_core::timeline::{Timeline, TimelineEntry, TimelineKind, TimelineTracker, sessions_of};
use kiln_core::{Dirs, Workspace};

use crate::motion::expand;
use crate::terminal_area::TerminalArea;
use crate::tickets_model::format_unix;
use crate::tokens::{HIT_TARGET, space, text};

/// Lines shown at first, and added by "Show older".
const PAGE: usize = 50;
const EVERY: Duration = Duration::from_secs(5);

#[derive(Debug, PartialEq)]
pub enum Row<'a> {
    /// `2026-12-23`, in UTC like the other times of the detail.
    Day(String),
    Entry(&'a TimelineEntry),
}

pub struct Listed<'a> {
    pub rows: Vec<Row<'a>>,
    /// Lines that came in while the list was being read, and wait.
    pub waiting: usize,
    /// Lines behind "Show older".
    pub older: usize,
}

/// The lines of `entries` (oldest first) that are `known`, newest first, at most `limit`, with a
/// row before each day's first.
pub fn listed<'a>(
    entries: &'a [TimelineEntry],
    known: &HashSet<String>,
    limit: usize,
) -> Listed<'a> {
    let mut rows = Vec::new();
    let (mut shown, mut waiting, mut older) = (0, 0, 0);
    let mut day = String::new();
    for e in entries.iter().rev() {
        if !known.contains(&e.id) {
            waiting += 1;
        } else if shown == limit {
            older += 1;
        } else {
            let (date, _) = stamp(e);
            if date != day {
                day = date;
                rows.push(Row::Day(day.clone()));
            }
            rows.push(Row::Entry(e));
            shown += 1;
        }
    }
    Listed {
        rows,
        waiting,
        older,
    }
}

/// Takes in the lines of a new read, unless the list is being read: then nothing that would move
/// what is on screen.
pub fn take_in(known: &mut HashSet<String>, entries: &[TimelineEntry], reading: bool) {
    if !reading || known.is_empty() {
        *known = entries.iter().map(|e| e.id.clone()).collect();
    }
}

/// The date and the time of day.
fn stamp(e: &TimelineEntry) -> (String, String) {
    let full = format_unix(e.ts.unix_timestamp());
    let mut words = full.split(' ').map(str::to_owned);
    let date = words.next().unwrap_or_default();
    (date, words.next().unwrap_or_default())
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn line(kind: &TimelineKind) -> String {
    match kind {
        TimelineKind::Started => "Session started".to_owned(),
        TimelineKind::Ended { reason: Some(r) } => format!("Session ended ({r})"),
        TimelineKind::Ended { reason: None } => "Session ended".to_owned(),
        TimelineKind::Prompt { text } => one_line(text),
        TimelineKind::Edits { files } => match files.as_slice() {
            [file] => format!("edited {file}"),
            _ => format!("edited {} files", files.len()),
        },
        TimelineKind::Check(run) => {
            let outcome = match run.outcome {
                Outcome::Pass => "passed",
                Outcome::Fail => "failed",
                Outcome::Running => "running",
                Outcome::Stopped => "stopped",
                Outcome::Unseen => "ran, result not seen",
            };
            format!("{outcome}: {}", one_line(&run.command))
        }
        TimelineKind::Commit { hash, subject } => {
            let mut out = "committed".to_owned();
            for part in [hash, subject].into_iter().flatten() {
                out.push(' ');
                out.push_str(part);
            }
            out
        }
        TimelineKind::Asked { title, .. } => format!("asked: {}", one_line(title)),
        TimelineKind::Answered { title, answer, .. } => {
            format!(
                "answered: {} \u{2192} {}",
                one_line(title),
                one_line(answer)
            )
        }
    }
}

fn icon(kind: &TimelineKind) -> SharedString {
    match kind {
        TimelineKind::Started => "icons/square-terminal.svg".into(),
        TimelineKind::Ended { .. } => "icons/minus.svg".into(),
        TimelineKind::Prompt { .. } => "icons/send.svg".into(),
        TimelineKind::Edits { .. } => "icons/file-diff.svg".into(),
        TimelineKind::Check(run) => match run.outcome {
            Outcome::Pass => IconName::Check.path(),
            Outcome::Fail => IconName::Close.path(),
            _ => "icons/clock.svg".into(),
        },
        TimelineKind::Commit { .. } => "icons/diff.svg".into(),
        TimelineKind::Asked { .. } => "icons/hand.svg".into(),
        TimelineKind::Answered { .. } => "icons/id-card.svg".into(),
    }
}

/// What the reads keep from one to the next; it goes to the background thread and back.
#[derive(Default)]
struct Reader {
    index: Option<Index>,
    tracker: TimelineTracker,
}

impl Reader {
    /// The index is as the app's poll last synced it.
    fn read(&mut self, ws: &Workspace, dirs: &Dirs, ticket: &str) -> kiln_core::Result<Timeline> {
        let index = match &mut self.index {
            Some(index) => index,
            none => none.insert(Index::open(ws, dirs)?),
        };
        let key = workspace_key_of(ws);
        let mut sessions = sessions_of(index, ticket)?;
        sessions.retain(|s| s.workspace == key);
        let (checks, _) = ws.checks();
        self.tracker.refresh(index, dirs, &checks, &sessions)
    }
}

pub struct TimelineView {
    ws: Workspace,
    dirs: Dirs,
    area: Entity<TerminalArea>,
    ticket: String,
    open: bool,
    data: Option<Timeline>,
    error: Option<String>,
    known: HashSet<String>,
    limit: usize,
    /// The edits line last pressed.
    grown: Option<String>,
    grown_open: bool,
    hovered: bool,
    /// The header was on screen at the last paint: the list is not scrolled into.
    at_top: Rc<Cell<bool>>,
    /// The reading loop, while the section is open.
    task: Option<Task<()>>,
}

impl TimelineView {
    pub fn new(ws: Workspace, dirs: Dirs, area: Entity<TerminalArea>, ticket: String) -> Self {
        Self {
            ws,
            dirs,
            area,
            ticket,
            open: false,
            data: None,
            error: None,
            known: HashSet::new(),
            limit: PAGE,
            grown: None,
            grown_open: false,
            hovered: false,
            at_top: Rc::new(Cell::new(true)),
            task: None,
        }
    }

    /// At `if open`: Closing keeps the lines, for the collapse; opening reads afresh.
    pub fn set_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.open == open {
            return;
        }
        self.open = open;
        if open {
            self.known.clear();
            self.data = None;
            self.error = None;
        }
        self.task = open.then(|| self.reading_loop(cx));
        cx.notify();
    }

    /// The lines on screen, newest first (tests).
    #[cfg(test)]
    pub fn lines(&self) -> Vec<String> {
        let Some(data) = &self.data else {
            return Vec::new();
        };
        let rows = listed(&data.entries, &self.known, self.limit).rows;
        rows.iter()
            .filter_map(|r| match r {
                Row::Entry(e) => Some(line(&e.kind)),
                Row::Day(_) => None,
            })
            .collect()
    }

    /// The open section has read and found no line to show (tests).
    #[cfg(test)]
    pub fn says_nothing_yet(&self) -> bool {
        self.data.is_some() && self.lines().is_empty()
    }

    /// At `match this.update(cx, |this, cx| …`: Nothing is read for a sidebar that is off screen.
    fn reading_loop(&self, cx: &mut Context<Self>) -> Task<()> {
        let (ws, dirs, ticket) = (self.ws.clone(), self.dirs.clone(), self.ticket.clone());
        cx.spawn(async move |this, cx| {
            let mut reader = Reader::default();
            loop {
                match this.update(cx, |this, cx| this.area.read(cx).sidebar_hidden()) {
                    Ok(false) => {}
                    Ok(true) => {
                        cx.background_executor().timer(EVERY).await;
                        continue;
                    }
                    Err(_) => break,
                }
                let (ws, dirs, ticket) = (ws.clone(), dirs.clone(), ticket.clone());
                let (back, got) = cx
                    .background_executor()
                    .spawn(async move {
                        let got = reader.read(&ws, &dirs, &ticket);
                        (reader, got.map_err(|e| e.to_string()))
                    })
                    .await;
                reader = back;
                if this.update(cx, |this, cx| this.apply(got, cx)).is_err() {
                    break;
                }
                cx.background_executor().timer(EVERY).await;
            }
        })
    }

    fn apply(&mut self, got: Result<Timeline, String>, cx: &mut Context<Self>) {
        match got {
            Ok(data) => {
                let reading = self.hovered || !self.at_top.get();
                take_in(&mut self.known, &data.entries, reading);
                self.data = Some(data);
                self.error = None;
            }
            Err(e) => self.error = Some(format!("Could not read the timeline: {e}")),
        }
        cx.notify();
    }

    /// Where a line leads, but for edits, which grow.
    fn follow(&mut self, entry: &TimelineEntry, cx: &mut Context<Self>) {
        if let TimelineKind::Edits { .. } = &entry.kind {
            let same = self.grown.as_ref() == Some(&entry.id);
            self.grown_open = !(same && self.grown_open);
            self.grown = Some(entry.id.clone());
            cx.notify();
            return;
        }
        self.area.update(cx, |a, acx| match &entry.kind {
            TimelineKind::Asked { card, .. } | TimelineKind::Answered { card, .. } => {
                a.show_decision(card, acx);
            }
            _ => a.show_session(&entry.session, acx),
        });
    }

    fn row(
        &self,
        entry: &TimelineEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let area = self.area.read(cx);
        let living = area.living_terminal(&entry.session).flatten();
        let number = living.and_then(|_| area.session_terminal(&entry.session));
        let (name, number) = match number {
            Some((n, _)) => (format!("Session {n}"), format!("#{n}")),
            None => {
                let id = short_id(&entry.session);
                (format!("Session {id}"), format!("#{id}"))
            }
        };
        let (_, time) = stamp(entry);
        let words = line(&entry.kind);
        let full = match &entry.kind {
            TimelineKind::Prompt { text } => text.clone(),
            TimelineKind::Check(run) => run.command.clone(),
            _ => words.clone(),
        };
        let color = match &entry.kind {
            TimelineKind::Check(run) if run.outcome == Outcome::Pass => theme.success,
            TimelineKind::Check(run) if run.outcome == Outcome::Fail => theme.danger,
            _ => theme.muted_foreground,
        };
        let muted = |s: String| {
            div()
                .flex_none()
                .text_color(theme.muted_foreground)
                .child(s)
        };
        let followed = entry.clone();
        let button = Button::new(SharedString::from(format!("timeline-{}", entry.id)))
            .ghost()
            .xsmall()
            .w_full()
            .h(HIT_TARGET)
            .tooltip(format!("{name}: {full}"))
            .accessibility_label(format!("{time} {name}: {words}"))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(space::XS)
                    .child(Icon::empty().path(icon(&entry.kind)).text_color(color))
                    .child(muted(time.clone()))
                    .child(muted(number))
                    .child(div().flex_1().min_w_0().truncate().child(words)),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.follow(&followed, cx);
            }));
        let files = match &entry.kind {
            TimelineKind::Edits { files } if self.grown.as_ref() == Some(&entry.id) => files,
            _ => return button.into_any_element(),
        };
        let root = self
            .data
            .as_ref()
            .and_then(|d| d.roots.get(&entry.session))
            .cloned()
            .unwrap_or_default();
        let list = div().flex().flex_col().pl(space::LG).children(
            files
                .iter()
                .enumerate()
                .map(|(i, file)| self.file_row(i, &entry.session, &root, file, cx)),
        );
        let id = SharedString::from(format!("timeline-files-{}", entry.id));
        div()
            .flex()
            .flex_col()
            .child(button)
            .child(expand(id, self.grown_open, list, window, cx))
            .into_any_element()
    }

    /// A file of an edits line: its name opens the file, "Diff" the Session's diff of it.
    ///
    /// At `let diff = …`: A file outside the repository is not in its diff.
    fn file_row(
        &self,
        i: usize,
        session: &str,
        root: &str,
        file: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let path = Path::new(root).join(file);
        let diff = (!Path::new(file).is_absolute()).then(|| {
            let target = DiffTarget::session(session, file);
            Button::new(("timeline-diff", i))
                .ghost()
                .xsmall()
                .h(HIT_TARGET)
                .label("Diff")
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.area.update(cx, |a, acx| {
                        a.open_diff_tab(target.clone(), acx);
                    });
                }))
        });
        div()
            .flex()
            .items_center()
            .gap(space::XS)
            .child(
                Button::new(("timeline-file", i))
                    .ghost()
                    .xsmall()
                    .flex_1()
                    .min_w_0()
                    .h(HIT_TARGET)
                    .tooltip(file.to_owned())
                    .accessibility_label(format!("Open {file}"))
                    .child(div().flex_1().min_w_0().truncate().child(file.to_owned()))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.area.update(cx, |a, acx| {
                            if let Err(e) = a.open_file(&path, acx) {
                                a.set_notice(e, acx);
                            }
                        });
                    })),
            )
            .children(diff)
            .into_any_element()
    }
}

impl Render for TimelineView {
    /// At `.children((self.open && waiting > 0).then(||`: In the header, so that it takes no line
    /// of its own.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let quiet = |s: String| {
            div()
                .text_size(text::CAPTION)
                .text_color(theme.muted_foreground)
                .child(s)
        };
        let data = self.data.as_ref().map(|d| {
            let shown = listed(&d.entries, &self.known, self.limit);
            let rows: Vec<Result<String, Box<TimelineEntry>>> = shown
                .rows
                .into_iter()
                .map(|r| match r {
                    Row::Day(day) => Ok(day),
                    Row::Entry(e) => Err(Box::new(e.clone())),
                })
                .collect();
            (rows, shown.waiting, shown.older, d.unreadable.len())
        });
        let waiting = data.as_ref().map_or(0, |d| d.1);

        let at_top = self.at_top.clone();
        let header = div()
            .relative()
            .flex()
            .items_center()
            .gap(space::XS)
            .child(
                canvas(
                    move |bounds, window, _| {
                        at_top.set(window.content_mask().bounds.intersects(&bounds));
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(
                Button::new("timeline")
                    .ghost()
                    .small()
                    .h(HIT_TARGET)
                    .icon(if self.open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .label("Timeline")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.set_open(!this.open, cx);
                    })),
            )
            .children((self.open && waiting > 0).then(|| {
                Button::new("timeline-new")
                    .ghost()
                    .xsmall()
                    .h(HIT_TARGET)
                    .label(format!("Show {waiting} new"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(d) = &this.data {
                            take_in(&mut this.known, &d.entries, false);
                        }
                        cx.notify();
                    }))
            }));

        let mut body = div()
            .id("timeline-body")
            .flex()
            .flex_col()
            .on_hover(cx.listener(|this, hovered: &bool, _, _| this.hovered = *hovered));
        match data {
            None if self.error.is_none() => body = body.child(quiet("Reading\u{2026}".into())),
            None => {}
            Some((rows, _, older, unreadable)) => {
                if rows.is_empty() {
                    body = body.child(quiet("Nothing yet".into()));
                }
                for row in rows {
                    body = match row {
                        Ok(day) => body.child(quiet(format!("{day} UTC")).pt(space::XS)),
                        Err(entry) => body.child(self.row(&entry, window, cx)),
                    };
                }
                if older > 0 {
                    body = body.child(
                        Button::new("timeline-older")
                            .ghost()
                            .xsmall()
                            .h(HIT_TARGET)
                            .label("Show older")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.limit += PAGE;
                                cx.notify();
                            })),
                    );
                }
                if unreadable > 0 {
                    let s = if unreadable == 1 { "" } else { "s" };
                    body = body.child(quiet(format!(
                        "The event log of {unreadable} Session{s} could not be read"
                    )));
                }
            }
        }
        body = body.children(self.error.clone().map(quiet));

        div()
            .flex()
            .flex_col()
            .text_size(text::SMALL)
            .child(header)
            .child(expand("timeline-grown", self.open, body, window, cx))
    }
}

#[cfg(test)]
mod tests {
    use kiln_core::time::OffsetDateTime;

    use super::*;

    fn entry(id: &str, secs: i64) -> TimelineEntry {
        TimelineEntry {
            id: id.into(),
            ts: OffsetDateTime::from_unix_timestamp(secs).expect("a time"),
            session: "s".into(),
            terminal: None,
            kind: TimelineKind::Started,
        }
    }

    fn drawn(listed: &Listed<'_>) -> Vec<String> {
        listed
            .rows
            .iter()
            .map(|r| match r {
                Row::Day(day) => day.clone(),
                Row::Entry(e) => e.id.clone(),
            })
            .collect()
    }

    const DAY: i64 = 86_400;

    #[test]
    fn newest_first_with_a_row_before_each_day() {
        let entries = [entry("a", 0), entry("b", DAY), entry("c", DAY + 60)];
        let mut known = HashSet::new();
        take_in(&mut known, &entries, false);
        let all = listed(&entries, &known, PAGE);
        assert_eq!(drawn(&all), ["1970-01-02", "c", "b", "1970-01-01", "a"]);
        assert_eq!((all.waiting, all.older), (0, 0));
        let some = listed(&entries, &known, 2);
        assert_eq!(drawn(&some), ["1970-01-02", "c", "b"]);
        assert_eq!(some.older, 1);
    }

    /// At `entries.insert(1, entry("b", 10));`: One line at the top, and one between two that are
    /// shown.
    #[test]
    fn what_is_being_read_holds_its_place() {
        let mut entries = vec![entry("a", 0), entry("c", 20)];
        let mut known = HashSet::new();
        take_in(&mut known, &entries, true);
        entries.insert(1, entry("b", 10));
        entries.push(entry("d", 30));
        take_in(&mut known, &entries, true);
        let held = listed(&entries, &known, PAGE);
        assert_eq!(drawn(&held), ["1970-01-01", "c", "a"]);
        assert_eq!(held.waiting, 2);
        take_in(&mut known, &entries, false);
        let all = listed(&entries, &known, PAGE);
        assert_eq!(drawn(&all), ["1970-01-01", "d", "c", "b", "a"]);
    }
}
