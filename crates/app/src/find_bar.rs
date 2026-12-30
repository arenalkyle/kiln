//! Find in a terminal (Ctrl+Shift+F, Cmd+F on macOS): a small bar over the top right of the
//! terminal, so that nothing resizes. The search itself is `kiln_core::terminal::find`.

use std::cell::RefCell;
use std::mem;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, ClickEvent, Context, Entity, Focusable, MouseButton, SharedString,
    Subscription, Task, Window, actions, div, prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Escape, Input, InputEvent, InputState, SelectAll};
use gpui_component::{ActiveTheme, IconName, Sizable};
use kiln_core::terminal::TermMode;
use kiln_core::terminal::find::{Counts, Finder, Needle};
use kiln_core::terminal::fold_box;
use kiln_core::terminal::prompt_box;

use crate::motion;
use crate::terminal_view::{GUTTER, TerminalView};
use crate::tokens::{HIT_TARGET, radius, space, text};

actions!(kiln_terminal, [Find]);

/// New output is searched again at most this often.
const THROTTLE: Duration = Duration::from_millis(250);

/// Rows of the terminal that the bar lies over.
const COVERED_ROWS: usize = 2;

const WIDTH: f32 = 180.0;

pub(crate) struct FindBar {
    input: Entity<InputState>,
    /// The window `input` was made in.
    window: AnyWindowHandle,
    finder: Arc<Mutex<Finder>>,
    /// For the marks on screen: painting never waits for a search.
    pub(crate) needle: Rc<RefCell<Needle>>,
    /// The current match's mark ([`Finder::mark`]).
    pub(crate) mark: u64,
    pub(crate) counts: Counts,
    text: String,
    searched: Instant,
    /// The search for new output, waiting or running.
    job: Option<Task<()>>,
    /// Output came while `job` was at work.
    again: bool,
    _sub: Subscription,
}

fn lock(finder: &Mutex<Finder>) -> MutexGuard<'_, Finder> {
    finder.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `1000` as "1,000".
fn number(n: usize) -> String {
    if n < 1000 {
        n.to_string()
    } else {
        format!("{},{:03}", n / 1000, n % 1000)
    }
}

/// What the bar says beside the text.
fn count_text(c: Counts, empty: bool) -> String {
    let more = if c.capped { "+" } else { "" };
    let count = (!empty).then(|| format!("{} of {}{more}", number(c.current), number(c.total)));
    let screen = c.screen_only.then(|| "this screen only".to_owned());
    [count, screen]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
}

impl TerminalView {
    /// Opens the bar, or goes back to it with its text selected.
    pub(crate) fn open_find(&mut self, _: &Find, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(bar) = &self.find {
            let input = bar.input.clone();
            input.update(cx, |s, cx| s.focus(window, cx));
            window.dispatch_action(Box::new(SelectAll), cx);
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find"));
        let sub = cx.subscribe(&input, |this, _, ev: &InputEvent, cx| match ev {
            InputEvent::Change => this.find_changed(cx),
            InputEvent::PressEnter { shift, .. } => this.find_step(!shift, cx),
            _ => {}
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        self.find = Some(FindBar {
            input,
            window: window.window_handle(),
            finder: Arc::new(Mutex::new(Finder::new(""))),
            needle: Rc::new(RefCell::new(Needle::new(""))),
            mark: 0,
            counts: Counts::default(),
            text: String::new(),
            searched: cx.background_executor().now(),
            job: None,
            again: false,
            _sub: sub,
        });
        self.find_changed(cx);
    }

    /// Closes the bar and its marks; the terminal gets the keyboard, where it is scrolled to.
    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        window.focus(&self.focus_handle(cx), cx);
        cx.notify();
    }

    /// Other text starts over at its newest match.
    ///
    /// At `if text == bar.text && !text.is_empty()`: An input may report a change that left its
    /// text alone.
    fn find_changed(&mut self, cx: &mut Context<Self>) {
        let Some(bar) = &mut self.find else { return };
        let text = bar.input.read(cx).value().to_string();
        if text == bar.text && !text.is_empty() {
            return;
        }
        bar.text = text;
        bar.finder = Arc::new(Mutex::new(Finder::new(&bar.text)));
        bar.needle = Rc::new(RefCell::new(Needle::new(&bar.text)));
        bar.job = None;
        bar.again = false;
        self.find_now(None, cx);
    }

    fn find_step(&mut self, older: bool, cx: &mut Context<Self>) {
        self.find_now(Some(older), cx);
    }

    /// Searches at the user's word, and shows the current match.
    fn find_now(&mut self, older: Option<bool>, cx: &mut Context<Self>) {
        let handle = self.handle().clone();
        let Some(bar) = &mut self.find else { return };
        let moved = {
            let mut finder = lock(&bar.finder);
            let claude = handle.runs_claude();
            handle.with_model(|m| {
                match older {
                    Some(older) => finder.step(m, older),
                    None => finder.search(m),
                }
                let pinned = claude.then(|| prompt_box::pinned(m)).flatten();
                // A folded pane opens the part that hides the match.
                match finder.current_at(m).filter(|_| claude && m.folds()) {
                    Some((line, right)) => fold_box::reveal(m, line, right, COVERED_ROWS, pinned),
                    None => finder.reveal(m, COVERED_ROWS, pinned),
                }
            })
        };
        bar.read(cx.background_executor().now());
        if moved {
            self.scrolled_by_find();
        }
        cx.notify();
    }

    /// New output: searches again off the UI thread, keeping the current match and the view.
    ///
    /// At `bar.counts.screen_only = handle.with_model(|m| …`: Nothing to search: only "this screen
    /// only" can change.
    ///
    /// At `if Arc::strong_count(&finder) > 1`: Other text took its place: its mark must not cover
    /// the newer one.
    pub(crate) fn find_output(&mut self, cx: &mut Context<Self>) {
        let handle = self.handle().clone();
        let Some(bar) = &mut self.find else { return };
        if bar.text.is_empty() {
            bar.counts.screen_only = handle.with_model(|m| m.mode().contains(TermMode::ALT_SCREEN));
            return;
        }
        if bar.job.is_some() {
            bar.again = true;
            return;
        }
        let since = cx.background_executor().now() - bar.searched;
        let wait = THROTTLE.saturating_sub(since);
        let finder = bar.finder.clone();
        bar.job = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            cx.background_spawn(async move {
                let mut guard = lock(&finder);
                handle.with_model(|m| {
                    if Arc::strong_count(&finder) > 1 {
                        guard.search(m);
                    }
                });
            })
            .await;
            let _ = this.update(cx, |v, cx| {
                let Some(bar) = &mut v.find else { return };
                bar.job = None;
                bar.read(cx.background_executor().now());
                cx.notify();
                if mem::take(&mut bar.again) {
                    v.find_output(cx);
                }
            });
        }));
    }

    /// At `if self`: The tab went to another window: the input belongs to the old one.
    ///
    /// At `.on_mouse_down(MouseButton::Left, |_, _, cx| …`: The pane's own press would take the
    /// keyboard back to the terminal.
    pub(crate) fn render_find(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if self
            .find
            .as_ref()
            .is_some_and(|b| b.window != window.window_handle())
        {
            self.find = None;
        }
        let bar = self.find.as_ref()?;
        let theme = cx.theme();
        let count = count_text(bar.counts, bar.text.is_empty());
        let button = |id: &'static str, icon: IconName, tip: &'static str| {
            Button::new(id)
                .small()
                .w(HIT_TARGET)
                .h(HIT_TARGET)
                .flex_none()
                .ghost()
                .icon(icon)
                .tooltip(tip)
                .accessibility_label(tip)
        };
        let row = div()
            .flex()
            .items_center()
            .gap(space::XS)
            .p(space::XS)
            .rounded(radius::MD)
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .child(div().w(px(WIDTH)).child(Input::new(&bar.input).small()))
            .child(
                div()
                    .flex_none()
                    .px(space::XS)
                    .text_size(text::CAPTION)
                    .text_color(theme.muted_foreground)
                    .child(SharedString::from(count)),
            )
            .child(
                button("find-up", IconName::ChevronUp, "Older (Enter)")
                    .on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.find_step(true, cx))),
            )
            .child(
                button("find-down", IconName::ChevronDown, "Newer (Shift+Enter)")
                    .on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.find_step(false, cx))),
            )
            .child(
                button("find-close", IconName::Close, "Close (Esc)")
                    .on_click(cx.listener(|v, _: &ClickEvent, w, cx| v.close_find(w, cx))),
            );
        Some(
            div()
                .absolute()
                .top(space::XS)
                .right(px(GUTTER))
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_action(cx.listener(|v, _: &Escape, w, cx| v.close_find(w, cx)))
                .child(motion::wipe_in("find-bar", row)),
        )
    }

    /// What the bar says, for tests.
    #[cfg(test)]
    pub(crate) fn find_text(&self) -> Option<String> {
        let bar = self.find.as_ref()?;
        Some(count_text(bar.counts, bar.text.is_empty()))
    }
}

impl FindBar {
    fn read(&mut self, now: Instant) {
        let finder = lock(&self.finder);
        self.counts = finder.counts();
        self.mark = finder.mark();
        self.searched = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_count_reads_as_a_sentence() {
        let counts = |current, total, capped, screen_only| Counts {
            current,
            total,
            capped,
            screen_only,
        };
        assert_eq!(count_text(counts(3, 17, false, false), false), "3 of 17");
        assert_eq!(
            count_text(counts(1000, 1000, true, false), false),
            "1,000 of 1,000+"
        );
        assert_eq!(
            count_text(counts(0, 0, false, true), false),
            "0 of 0 · this screen only"
        );
        assert_eq!(count_text(counts(0, 0, false, false), true), "");
    }
}
