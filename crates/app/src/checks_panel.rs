//! The check button of the status bar and the log that grows out of it: the test, build and lint
//! runs seen in the focused Claude Session ([`kiln_core::digest`]). A pass is only ever worded
//! when the run's result was seen.

use std::collections::HashMap;

use gpui::{
    AnyElement, Context, Entity, FocusHandle, IntoElement, MouseDownEvent, Pixels, Point, Render,
    SharedString, Window, div, prelude::*, px,
};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{ActiveTheme, IconName, IconNamed, Theme};
use kiln_core::checks::{CheckKind, CheckRun, Outcome};
use kiln_core::digest::Digest;
use kiln_core::result::format_duration;
use kiln_core::time::OffsetDateTime;
use kiln_core::windows::WindowId;

use crate::cards_model::relative_time;
use crate::cards_panel::ClosePanel;
use crate::terminal_area::TerminalArea;
use crate::tokens::{radius, space, text};

pub const CHECKS_WIDTH: f32 = 640.0;
/// Rows of the log.
pub const MAX_ROWS: usize = 50;
/// Longest scope the button writes out; the tooltip has all of it.
const SCOPE_CHARS: usize = 40;
const TIME_CELL: f32 = 64.0;
const SCOPE_CELL: f32 = 150.0;
const RESULT_CELL: f32 = 150.0;
const DURATION_CELL: f32 = 56.0;

/// What the icon says; the words always say the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// A pass with nothing changed since.
    Pass,
    Fail,
    Other,
}

impl Mark {
    pub fn icon(self) -> SharedString {
        match self {
            Self::Pass => IconName::Check.path(),
            Self::Fail => IconName::Close.path(),
            Self::Other => "icons/clock.svg".into(),
        }
    }

    pub fn color(self, theme: &Theme) -> gpui::Hsla {
        match self {
            Self::Pass => theme.success,
            Self::Fail => theme.danger,
            Self::Other => theme.muted_foreground,
        }
    }
}

/// What stays of the changed count in a narrow bar, so a stale run never reads as current.
pub const STALE_SHORT: &str = " \u{b7} stale";

/// The check button's parts; a narrow bar leaves out the scope, then shortens the changed count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    pub mark: Mark,
    pub result: String,
    pub scope: Option<String>,
    pub changed: Option<String>,
    /// Out of date, or no run at all.
    pub muted: bool,
    /// The run shown, by start and outcome; `None` without one.
    pub run: Option<(OffsetDateTime, Outcome)>,
}

impl Label {
    pub fn text(&self, scope: bool, changed: bool) -> String {
        let mut out = self.result.clone();
        if let Some(s) = self.scope.as_ref().filter(|_| scope) {
            out.push(' ');
            out.push_str(s);
        }
        if let Some(c) = &self.changed {
            out.push_str(if changed { c } else { STALE_SHORT });
        }
        out
    }
}

/// At `Outcome::Fail => match counts.filter(|c| c.failed …`: A later step can fail although every
/// counted test passed.
pub(crate) fn result_text(run: &CheckRun) -> String {
    let noun = match run.kind {
        CheckKind::Test => "tests",
        CheckKind::Build => "build",
        CheckKind::Lint => "lint",
    };
    let test = run.kind == CheckKind::Test;
    let counts = run.counts.filter(|_| test);
    match run.outcome {
        Outcome::Pass => match counts {
            Some(c) if c.total() == 0 => "0 tests ran".to_owned(),
            Some(c) => format!("{}/{} pass", c.passed, c.total()),
            None => format!("{noun} pass"),
        },
        Outcome::Fail => match counts.filter(|c| c.failed > 0) {
            Some(c) => format!("{}/{} failed", c.failed, c.total()),
            None => format!("{noun} failed"),
        },
        Outcome::Running => format!("{noun} running"),
        Outcome::Stopped => format!("{noun} stopped"),
        Outcome::Unseen => format!("{noun} ran, result not seen"),
    }
}

fn changed_text(files: u32) -> Option<String> {
    match files {
        0 => None,
        1 => Some(" \u{b7} 1 file changed since".to_owned()),
        n => Some(format!(" \u{b7} {n} files changed since")),
    }
}

fn mark_of(run: &CheckRun) -> Mark {
    match run.outcome {
        Outcome::Pass if run.changed_after == 0 => Mark::Pass,
        Outcome::Fail => Mark::Fail,
        _ => Mark::Other,
    }
}

fn short(scope: &str) -> String {
    if scope.chars().count() <= SCOPE_CHARS {
        return format!("({scope})");
    }
    let cut: String = scope.chars().take(SCOPE_CHARS - 1).collect();
    format!("({cut}\u{2026})")
}

/// The button for a Session: its latest test run, without one the latest build or lint, without
/// any "no test run seen" once it changed a file.
pub fn label(digest: &Digest) -> Option<Label> {
    let run = digest
        .checks
        .iter()
        .find(|r| r.kind == CheckKind::Test)
        .or_else(|| digest.checks.first());
    let Some(run) = run else {
        return digest.changed_file.then(|| Label {
            mark: Mark::Other,
            result: "no test run seen".to_owned(),
            scope: None,
            changed: None,
            muted: true,
            run: None,
        });
    };
    Some(Label {
        mark: mark_of(run),
        result: result_text(run),
        scope: (!run.scope.is_empty()).then(|| short(&run.scope)),
        changed: changed_text(run.changed_after),
        muted: run.changed_after > 0,
        run: Some((run.started, run.outcome)),
    })
}

/// One run in the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub time: String,
    /// On one line.
    pub command: String,
    pub full: String,
    pub scope: String,
    pub result: String,
    pub mark: Mark,
    pub stale: bool,
    pub duration: String,
}

/// The log, newest first.
pub fn rows(digest: &Digest, now: OffsetDateTime) -> Vec<Row> {
    digest
        .checks
        .iter()
        .take(MAX_ROWS)
        .map(|run| {
            let mut result = result_text(run);
            if run.subagent {
                result.push_str(" \u{b7} sub-agent");
            }
            Row {
                time: relative_time(run.started, now),
                command: run.command.split_whitespace().collect::<Vec<_>>().join(" "),
                full: run.command.clone(),
                scope: run.scope.clone(),
                result,
                mark: mark_of(run),
                stale: run.changed_after > 0,
                duration: run
                    .duration
                    .map_or_else(String::new, |d| format_duration(d.as_secs())),
            }
        })
        .collect()
}

/// Which Sessions' shown run has ended since the last look, for the button's one pulse.
#[derive(Default)]
pub struct RunEnds {
    seen: HashMap<String, Option<(OffsetDateTime, Outcome)>>,
}

impl RunEnds {
    pub fn update(&mut self, digests: &HashMap<String, Digest>) -> Vec<String> {
        let mut ended = Vec::new();
        for (session, digest) in digests {
            let now = label(digest).and_then(|l| l.run);
            let before = self.seen.insert(session.clone(), now);
            if let (Some(before), Some(run)) = (before, now)
                && before != now
                && run.1 != Outcome::Running
            {
                ended.push(session.clone());
            }
        }
        self.seen.retain(|s, _| digests.contains_key(s));
        ended
    }
}

/// The log of one Session's runs. The status bar owns it; one panel at a time.
pub struct ChecksPanel {
    area: Entity<TerminalArea>,
    window: WindowId,
    /// The Session it was opened for.
    session: String,
    open: bool,
    focus: FocusHandle,
    prior: Option<FocusHandle>,
    /// Whether a point is on what opens the panel, which closes it by itself.
    on_opener: Box<dyn Fn(Point<Pixels>) -> bool>,
}

impl ChecksPanel {
    pub fn new(
        area: Entity<TerminalArea>,
        window: WindowId,
        on_opener: Box<dyn Fn(Point<Pixels>) -> bool>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&area, |this, area, cx| {
            let area = area.read(cx);
            if area.cards_open() && area.cards_window() == this.window {
                this.open = false;
            }
            cx.notify();
        })
        .detach();
        Self {
            area,
            window,
            session: String::new(),
            open: false,
            focus: cx.focus_handle(),
            prior: None,
            on_opener,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// A click on the button: opens the log of `session`, or collapses it back.
    pub fn toggle(&mut self, session: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            return self.dismiss(window, cx);
        }
        let id = self.window;
        self.area.update(cx, |a, acx| {
            if a.cards_open() && a.cards_window() == id {
                a.set_cards_open(false, acx);
            }
        });
        self.session = session;
        self.open = true;
        self.prior = window.focused(cx);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Closes on Esc or a second click: the keyboard goes back where it was.
    pub fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(prior) = self.prior.take() {
            window.focus(&prior, cx);
        }
        self.open = false;
        cx.notify();
    }

    /// The rows as they are now.
    pub fn rows(&self, cx: &gpui::App) -> Vec<Row> {
        self.area
            .read(cx)
            .digests()
            .get(&self.session)
            .map_or_else(Vec::new, |d| rows(d, OffsetDateTime::now_utc()))
    }
}

fn line(i: usize, row: Row, theme: &Theme) -> AnyElement {
    let muted = theme.muted_foreground;
    let full = SharedString::from(row.full);
    let cell =
        |width: f32, content: String| div().flex_none().w(px(width)).truncate().child(content);
    div()
        .flex()
        .items_center()
        .gap(space::SM)
        .child(cell(TIME_CELL, row.time).text_color(muted))
        .child(
            div()
                .id(("check-command", i))
                .flex_1()
                .min_w_0()
                .truncate()
                .tooltip(move |window, cx| {
                    gpui_component::tooltip::Tooltip::new(full.clone()).build(window, cx)
                })
                .child(row.command),
        )
        .child(cell(SCOPE_CELL, row.scope).text_color(muted))
        .child(
            div()
                .flex_none()
                .w(px(RESULT_CELL))
                .flex()
                .items_center()
                .gap(space::XS)
                .child(
                    gpui_component::Icon::default()
                        .path(row.mark.icon())
                        .text_color(row.mark.color(theme)),
                )
                .child(
                    div()
                        .min_w_0()
                        .when(row.stale, |d| d.text_color(muted))
                        .child(row.result),
                ),
        )
        .child(cell(DURATION_CELL, row.duration).text_right())
        .into_any_element()
}

impl Render for ChecksPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let rows = self.rows(cx);
        let empty = rows.is_empty();
        let body: Vec<AnyElement> = rows
            .into_iter()
            .enumerate()
            .map(|(i, r)| line(i, r, &theme))
            .collect();

        div()
            .id("checks-panel")
            .key_context("KilnPanel")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &ClosePanel, window, cx| this.dismiss(window, cx)))
            .on_mouse_down_out(cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                if this.open && !(this.on_opener)(ev.position) {
                    this.dismiss(window, cx);
                }
            }))
            .occlude()
            .w(px(CHECKS_WIDTH))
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
                    .id("checks-scroll")
                    .flex()
                    .flex_col()
                    .gap(space::XS)
                    .max_h(px(440.0))
                    .children(body)
                    .when(empty, |d| d.child("No test, build or lint run seen."))
                    .overflow_y_scrollbar(),
            )
            .child(crate::ui::paint_probe("checks-panel"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kiln_core::checks::Counts;
    use std::time::Duration;

    fn at(secs: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(secs).expect("time")
    }

    fn run(kind: CheckKind, outcome: Outcome, counts: Option<(u64, u64)>) -> CheckRun {
        CheckRun {
            started: at(100),
            ended: None,
            duration: None,
            command: "cargo test\n  --workspace".to_owned(),
            kind,
            scope: "kiln/*".to_owned(),
            outcome,
            counts: counts.map(|(passed, failed)| Counts {
                passed,
                failed,
                skipped: 2,
            }),
            changed_after: 0,
            subagent: false,
        }
    }

    fn of(checks: Vec<CheckRun>) -> Digest {
        Digest {
            checks,
            ..Digest::default()
        }
    }

    fn worded(kind: CheckKind, outcome: Outcome, counts: Option<(u64, u64)>) -> (String, Mark) {
        let l = label(&of(vec![run(kind, outcome, counts)])).expect("a label");
        (l.text(true, true), l.mark)
    }

    #[test]
    fn a_label_for_each_outcome() {
        use CheckKind::{Build, Lint, Test};
        use Outcome::{Fail, Pass, Running, Stopped, Unseen};
        for (kind, outcome, counts, text, mark) in [
            (
                Test,
                Pass,
                Some((745, 0)),
                "745/745 pass (kiln/*)",
                Mark::Pass,
            ),
            (
                Test,
                Fail,
                Some((742, 3)),
                "3/745 failed (kiln/*)",
                Mark::Fail,
            ),
            (
                Test,
                Fail,
                Some((745, 0)),
                "tests failed (kiln/*)",
                Mark::Fail,
            ),
            (Test, Pass, Some((0, 0)), "0 tests ran (kiln/*)", Mark::Pass),
            (Test, Pass, None, "tests pass (kiln/*)", Mark::Pass),
            (Test, Fail, None, "tests failed (kiln/*)", Mark::Fail),
            (Test, Running, None, "tests running (kiln/*)", Mark::Other),
            (Test, Stopped, None, "tests stopped (kiln/*)", Mark::Other),
            (
                Test,
                Unseen,
                Some((5, 0)),
                "tests ran, result not seen (kiln/*)",
                Mark::Other,
            ),
            (Build, Pass, None, "build pass (kiln/*)", Mark::Pass),
            (
                Lint,
                Unseen,
                None,
                "lint ran, result not seen (kiln/*)",
                Mark::Other,
            ),
        ] {
            assert_eq!(worded(kind, outcome, counts), (text.to_owned(), mark));
        }
    }

    #[test]
    fn the_latest_test_run_wins_over_a_later_build() {
        let d = of(vec![
            run(CheckKind::Build, Outcome::Pass, None),
            run(CheckKind::Test, Outcome::Fail, None),
        ]);
        assert_eq!(label(&d).expect("a label").result, "tests failed");
    }

    #[test]
    fn a_stale_run_is_muted_and_drops_the_scope_before_the_count() {
        let mut r = run(CheckKind::Test, Outcome::Pass, Some((3, 0)));
        r.changed_after = 3;
        let l = label(&of(vec![r])).expect("a label");
        assert_eq!((l.mark, l.muted), (Mark::Other, true));
        assert_eq!(
            l.text(true, true),
            "3/3 pass (kiln/*) \u{b7} 3 files changed since"
        );
        assert_eq!(l.text(false, true), "3/3 pass \u{b7} 3 files changed since");
        assert_eq!(l.text(false, false), "3/3 pass \u{b7} stale");
    }

    #[test]
    fn without_a_run_only_a_session_that_changed_a_file_says_so() {
        assert_eq!(label(&Digest::default()), None);
        let d = Digest {
            changed_file: true,
            ..Digest::default()
        };
        let l = label(&d).expect("a label");
        assert_eq!(l.text(true, true), "no test run seen");
        assert!(l.muted);
    }

    #[test]
    fn rows_are_one_line_capped_and_name_a_sub_agent() {
        let mut first = run(CheckKind::Test, Outcome::Pass, Some((2, 0)));
        first.subagent = true;
        first.duration = Some(Duration::from_secs(63));
        let mut all = vec![first];
        all.resize(MAX_ROWS + 5, run(CheckKind::Build, Outcome::Fail, None));
        let got = rows(&of(all), at(400));
        assert_eq!(got.len(), MAX_ROWS);
        assert_eq!(got[0].time, "5m ago");
        assert_eq!(got[0].command, "cargo test --workspace");
        assert_eq!(got[0].result, "2/2 pass \u{b7} sub-agent");
        assert_eq!(got[0].duration, "1m 03s");
        assert_eq!(got[1].duration, "");
    }

    #[test]
    fn a_run_end_is_told_once_and_not_at_first_sight() {
        let digests = |outcome| {
            HashMap::from([(
                "s".to_owned(),
                of(vec![run(CheckKind::Test, outcome, None)]),
            )])
        };
        let mut ends = RunEnds::default();
        assert!(ends.update(&digests(Outcome::Running)).is_empty());
        assert_eq!(ends.update(&digests(Outcome::Pass)), ["s"]);
        assert!(ends.update(&digests(Outcome::Pass)).is_empty());
        assert!(
            RunEnds::default()
                .update(&digests(Outcome::Pass))
                .is_empty()
        );
    }
}
