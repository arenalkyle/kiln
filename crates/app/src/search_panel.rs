//! The search box (Ctrl+Shift+S, Cmd+Shift+S on macOS): past Sessions by their words. Results
//! come while typing, up and down choose, Enter goes to the Session, Esc closes. The index is
//! opened, brought up to date and asked off the UI thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, EventEmitter, Focusable, FontWeight,
    HighlightStyle, KeyBinding, MouseDownEvent, Pixels, Point, SharedString, StyledText,
    Subscription, Window, actions, div, prelude::*, px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{Escape, Input, InputEvent, InputState, MoveDown, MoveUp};
use kiln_core::index::Index;
use kiln_core::search::{Hit, SearchIndex, SearchQuery, SearchResults, TicketNames};
use kiln_core::{Dirs, Workspace};

use crate::motion::wipe_in;
use crate::terminal_area::TerminalArea;
use crate::tokens::{HIT_TARGET, radius, space, text};

actions!(kiln_search, [OpenSearch]);

/// How long after the last key the index is asked.
const DEBOUNCE: Duration = Duration::from_millis(150);
/// Rows drawn at once; the list scrolls with the selection.
const ROWS: usize = 6;
const SESSIONS: usize = 30;

pub fn bind_keys(cx: &mut App) {
    let key = if cfg!(target_os = "macos") {
        "cmd-shift-s"
    } else {
        "ctrl-shift-s"
    };
    cx.bind_keys([KeyBinding::new(key, OpenSearch, Some("TerminalArea"))]);
}

/// What the box shows, and which answer it is from. An older answer never replaces a newer one.
#[derive(Default)]
struct Found {
    asked: u64,
    answered: u64,
    hits: Vec<Hit>,
    selected: usize,
    /// The index had read everything when it answered.
    complete: bool,
    error: Option<String>,
    /// Why older Sessions could not be read; no answer takes it away.
    unread: Option<String>,
    /// The first question about the words in the box now.
    typed: u64,
}

impl Found {
    /// A new question; its number goes with its answer.
    fn ask(&mut self) -> u64 {
        self.asked += 1;
        self.asked
    }

    /// The words changed; [`Self::stale`] until a question asked from here on is answered.
    fn retype(&mut self) {
        self.typed = self.asked + 1;
    }

    /// The list is still that of other words.
    fn stale(&self) -> bool {
        self.answered < self.typed
    }

    /// Nothing is asked for: the list empties and no answer on its way comes back.
    fn clear(&mut self) {
        self.answered = self.ask();
        self.hits.clear();
        self.selected = 0;
        self.error = None;
    }

    /// Takes the answer to question `n`. The chosen Session stays chosen when the same words
    /// are asked again.
    fn answer(&mut self, n: u64, result: Result<SearchResults, String>, again: bool) -> bool {
        if n <= self.answered {
            return false;
        }
        self.answered = n;
        let kept = self
            .hits
            .get(self.selected)
            .filter(|_| again)
            .map(|h| h.session.clone());
        match result {
            Ok(r) => {
                self.hits = r.hits;
                self.complete = r.complete;
                self.error = None;
            }
            Err(e) => {
                self.hits.clear();
                self.error = Some(e);
            }
        }
        self.selected = kept
            .and_then(|id| self.hits.iter().position(|h| h.session == id))
            .unwrap_or(0);
        true
    }

    fn step(&mut self, by: isize) {
        let n = self.hits.len();
        if n > 0 {
            self.selected = (self.selected as isize + by).rem_euclid(n as isize) as usize;
        }
    }

    /// The line under the list. `reading` while older Sessions are still being read.
    fn note(&self, words: &str, reading: bool) -> String {
        if let Some(e) = self.error.as_ref().or(self.unread.as_ref()) {
            return e.clone();
        }
        let mut parts = Vec::new();
        if words.trim().is_empty() {
            parts.push("Words from a prompt, reply, command or file name");
        } else if self.hits.is_empty() && self.answered == self.asked {
            parts.push("Nothing found");
        }
        if reading {
            parts.push("Still reading older Sessions");
        }
        parts.join(" \u{b7} ")
    }
}

pub enum SearchEvent {
    /// A Session was picked.
    Pick(String),
    /// Closed without a pick; `true` when focus should go back where it was.
    Dismiss(bool),
    /// Closed by a press outside the box, here.
    Outside(Point<Pixels>),
}

/// Stops the reading when the box goes.
struct Stop(Arc<AtomicBool>);

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

pub struct SearchPanel {
    area: Entity<TerminalArea>,
    input: Entity<InputState>,
    source: (Workspace, Dirs),
    found: Found,
    /// The index is being brought up to date.
    reading: bool,
    /// Said instead of the usual line, until the next key.
    notice: Option<&'static str>,
    focus_pending: bool,
    _stop: Stop,
    _sub: Subscription,
}

impl EventEmitter<SearchEvent> for SearchPanel {}

impl SearchPanel {
    /// `source` is where the Sessions of `area` are kept.
    ///
    /// At `InputEvent::PressEnter { .. } if …`: Not the hit of the words before these.
    pub fn new(
        area: Entity<TerminalArea>,
        source: (Workspace, Dirs),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search past Sessions"));
        let sub = cx.subscribe(&input, |this, _, ev: &InputEvent, cx| match ev {
            InputEvent::Change => this.changed(cx),
            InputEvent::PressEnter { .. } if !this.found.stale() => {
                this.accept(this.found.selected, cx);
            }
            _ => {}
        });
        let stop = Arc::new(AtomicBool::new(false));
        let panel = Self {
            area,
            input,
            source,
            found: Found::default(),
            reading: true,
            notice: None,
            focus_pending: true,
            _stop: Stop(stop.clone()),
            _sub: sub,
        };
        panel.read_older(stop, cx);
        panel
    }

    /// At `if !this.words(cx).trim().is_empty()`: What came in since the last answer is shown.
    fn read_older(&self, stop: Arc<AtomicBool>, cx: &mut Context<Self>) {
        let (ws, dirs) = self.source.clone();
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(async move {
                    let names = TicketNames::from_index(&Index::open(&ws, &dirs)?)?;
                    SearchIndex::open(&ws, &dirs)?
                        .sync(&dirs, &names, &|| stop.load(Ordering::Relaxed))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.reading = false;
                if let Err(e) = done {
                    this.found.unread = Some(e.to_string());
                    cx.notify();
                    return;
                }
                if !this.words(cx).trim().is_empty() {
                    this.search(Duration::ZERO, true, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn words(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        if self.words(cx).trim().is_empty() {
            self.found.clear();
        } else {
            self.found.retype();
            self.search(DEBOUNCE, false, cx);
        }
        cx.notify();
    }

    /// Asks the index after `wait`, unless something else was asked meanwhile.
    fn search(&mut self, wait: Duration, again: bool, cx: &mut Context<Self>) {
        let again = again && !self.found.stale();
        let n = self.found.ask();
        let (ws, dirs) = self.source.clone();
        let query = SearchQuery {
            text: self.words(cx),
            limit: SESSIONS,
            ..Default::default()
        };
        cx.spawn(async move |this, cx| {
            if !wait.is_zero() {
                cx.background_executor().timer(wait).await;
            }
            if !this
                .update(cx, |this, _| this.found.asked == n)
                .unwrap_or(false)
            {
                return;
            }
            let result = cx
                .background_executor()
                .spawn(async move {
                    SearchIndex::open(&ws, &dirs)
                        .and_then(|index| index.search(&query))
                        .map_err(|e| e.to_string())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.found.answer(n, result, again) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn accept(&mut self, row: usize, cx: &mut Context<Self>) {
        if let Some(hit) = self.found.hits.get(row) {
            cx.emit(SearchEvent::Pick(hit.session.clone()));
        }
    }

    /// The keyboard is in the box.
    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.input.focus_handle(cx).is_focused(window)
    }

    /// The picked Session is in no list of this Workspace.
    pub fn gone(&mut self, cx: &mut Context<Self>) {
        self.notice = Some("Kiln has no record of that Session any more");
        cx.notify();
    }

    /// The Sessions of the list, best first (tests).
    #[cfg(test)]
    pub fn sessions(&self) -> Vec<String> {
        self.found.hits.iter().map(|h| h.session.clone()).collect()
    }

    fn row(&self, row: usize, hit: &Hit, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let area = self.area.read(cx);
        let ticket = hit
            .ticket
            .as_deref()
            .filter(|_| area.tickets_enabled())
            .map(|t| format!(" \u{b7} {t}"))
            .unwrap_or_default();
        let at = hit.started_at;
        let head = format!(
            "Session {}{ticket} \u{b7} {}-{:02}-{:02}",
            area.session_name(&hit.session),
            at.year(),
            u8::from(at.month()),
            at.day()
        );
        let excerpt = hit.excerpts.first().map(|e| {
            let bold = HighlightStyle {
                font_weight: Some(FontWeight::BOLD),
                ..Default::default()
            };
            StyledText::new(SharedString::from(e.text.clone()))
                .with_highlights(e.marks.iter().map(|&(from, to)| (from..to, bold)))
        });
        div()
            .id(("search-row", row))
            .min_h(HIT_TARGET)
            .px(space::SM)
            .py(space::XS)
            .rounded(radius::SM)
            .cursor_pointer()
            .when(row == self.found.selected, |d| d.bg(theme.secondary))
            .hover(|d| d.bg(theme.secondary))
            .on_click(cx.listener(move |v, _: &ClickEvent, _, cx| v.accept(row, cx)))
            .child(
                div()
                    .truncate()
                    .text_size(text::CAPTION)
                    .text_color(theme.muted_foreground)
                    .child(head),
            )
            .children(excerpt.map(|x| div().line_clamp(2).child(x)))
            .into_any_element()
    }
}

impl Render for SearchPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.focus_pending) {
            self.input.update(cx, |s, cx| s.focus(window, cx));
        }
        let theme = cx.theme().clone();
        let note = match self.notice {
            Some(n) => n.to_owned(),
            None => self.found.note(&self.words(cx), self.reading),
        };
        let first = self.found.selected.saturating_sub(ROWS - 1);
        let hits: Vec<(usize, Hit)> = self
            .found
            .hits
            .iter()
            .cloned()
            .enumerate()
            .skip(first)
            .take(ROWS)
            .collect();
        let rows: Vec<AnyElement> = hits
            .iter()
            .map(|(row, hit)| self.row(*row, hit, cx))
            .collect();
        let card = div()
            .id("search-box")
            .occlude()
            .w(px(560.0))
            .max_w_full()
            .p(space::XS)
            .flex()
            .flex_col()
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .text_size(text::SMALL)
            .border_1()
            .border_color(theme.border)
            .rounded(radius::SM)
            .shadow_lg()
            .capture_action(cx.listener(|v, _: &MoveUp, _, cx| {
                cx.stop_propagation();
                v.found.step(-1);
                cx.notify();
            }))
            .capture_action(cx.listener(|v, _: &MoveDown, _, cx| {
                cx.stop_propagation();
                v.found.step(1);
                cx.notify();
            }))
            .capture_action(cx.listener(|_, _: &Escape, _, cx| {
                cx.stop_propagation();
                cx.emit(SearchEvent::Dismiss(true));
            }))
            .on_mouse_down_out(cx.listener(|_, ev: &MouseDownEvent, _, cx| {
                cx.emit(SearchEvent::Outside(ev.position));
            }))
            .child(Input::new(&self.input))
            .children(rows)
            .when(!note.is_empty(), |d| {
                d.child(
                    div()
                        .px(space::SM)
                        .py(space::XS)
                        .text_color(theme.muted_foreground)
                        .child(note),
                )
            });
        wipe_in("search-box-in", card)
    }
}

#[cfg(test)]
mod tests {
    use kiln_core::time::OffsetDateTime;

    use super::*;

    fn results(ids: &[&str], complete: bool) -> Result<SearchResults, String> {
        Ok(SearchResults {
            hits: ids
                .iter()
                .map(|id| Hit {
                    session: (*id).to_owned(),
                    ticket: None,
                    title: None,
                    cwd: String::new(),
                    started_at: OffsetDateTime::UNIX_EPOCH,
                    excerpts: Vec::new(),
                })
                .collect(),
            complete,
        })
    }

    fn shown(found: &Found) -> Vec<&str> {
        found.hits.iter().map(|h| h.session.as_str()).collect()
    }

    #[test]
    fn an_older_answer_never_replaces_a_newer_one() {
        let mut f = Found::default();
        let (first, second) = (f.ask(), f.ask());
        assert!(f.answer(second, results(&["b"], true), false));
        assert!(!f.answer(first, results(&["a"], true), false));
        assert_eq!(shown(&f), ["b"]);
        let late = f.ask();
        f.clear();
        assert!(!f.answer(late, results(&["a"], true), false));
        assert!(f.hits.is_empty());
    }

    #[test]
    fn up_and_down_go_round_and_the_choice_stays_when_asked_again() {
        let mut f = Found::default();
        f.step(1);
        assert_eq!(f.selected, 0);
        let n = f.ask();
        f.answer(n, results(&["a", "b", "c"], false), false);
        f.step(-1);
        assert_eq!(f.selected, 2);
        f.step(1);
        f.step(1);
        assert_eq!(f.selected, 1);
        let n = f.ask();
        f.answer(n, results(&["new", "a", "b"], true), true);
        assert_eq!(f.selected, 2);
        let n = f.ask();
        f.answer(n, results(&["new", "a", "b"], true), false);
        assert_eq!(f.selected, 0);
    }

    #[test]
    fn new_words_make_the_list_stale_until_they_are_answered() {
        let mut f = Found::default();
        f.retype();
        let n = f.ask();
        assert!(f.stale());
        f.answer(n, results(&["a"], true), false);
        assert!(!f.stale());
        f.retype();
        assert!(f.stale());
        let n = f.ask();
        f.answer(n, results(&["b"], true), false);
        assert!(!f.stale());
    }

    #[test]
    fn the_line_under_the_list() {
        let mut f = Found::default();
        assert_eq!(
            f.note("  ", false),
            "Words from a prompt, reply, command or file name"
        );
        let n = f.ask();
        assert_eq!(f.note("x", false), "", "no answer yet");
        f.answer(n, results(&[], false), false);
        assert_eq!(
            f.note("x", true),
            "Nothing found \u{b7} Still reading older Sessions"
        );
        assert_eq!(f.note("x", false), "Nothing found");
        let n = f.ask();
        f.answer(n, Err("made by a newer Kiln".into()), false);
        assert_eq!(f.note("x", false), "made by a newer Kiln");
        f.unread = Some("cannot read the logs".into());
        let n = f.ask();
        f.answer(n, results(&["a"], false), false);
        assert_eq!(f.note("x", false), "cannot read the logs");
    }
}
