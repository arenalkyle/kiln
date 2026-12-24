//! The activity log (19.2, 28.1): a small card at the bottom right of a window with what the
//! focused Session's agent last did, read from its event log (see [`kiln_core::activity`]). It is
//! opened from the status bar and goes away by itself. The Session's unseen warnings are the
//! exception (22.2): they come up by themselves, without the steps, and stay until "Seen"; with
//! the log open they are pinned above the steps.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    Context, Entity, FocusHandle, IntoElement, Render, ScrollHandle, SharedString, Window, div,
    prelude::*, px,
};
use gpui_component::button::Button;
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme, Icon, Sizable};
use kiln_core::activity::{ActivityCache, ActivityEntry, ActivityKind, PathCtx};
use kiln_core::session::SessionState;
use kiln_core::warnings::Warning;
use kiln_core::windows::WindowId;

use crate::cards_panel::ClosePanel;
use crate::motion::{expand, grow};
use crate::terminal_area::TerminalArea;
use crate::tokens::{HIT_TARGET, radius, space, text};
use crate::ui::paint_probe;
use crate::warnings_model;
use kiln_core::terminal::TerminalId;

/// How often the focused Session's log is looked at (inside the Doherty threshold).
const EVERY: Duration = Duration::from_millis(300);
/// This long after the last step, or after the pointer was last over it, the log goes.
const IDLE_AFTER: Duration = Duration::from_secs(8);
/// Steps the log shows.
const STEPS: usize = 30;
const WIDTH: f32 = 300.0;

/// What to read: a Session, its log and its folder.
struct Source {
    session: String,
    log: PathBuf,
    cwd: String,
}

/// "Edited src/a.rs ×3".
///
/// At `let what = …`: A command can have several lines.
fn line(e: &ActivityEntry) -> String {
    let verb = match e.kind {
        ActivityKind::Read => "Read",
        ActivityKind::Edited => "Edited",
        ActivityKind::Created => "Created",
        ActivityKind::Deleted => "Deleted",
        ActivityKind::Searched => "Searched",
        ActivityKind::Command => "Ran",
    };
    let what = e.path.as_deref().or(e.detail.as_deref()).unwrap_or(&e.tool);
    let what = what.lines().next().unwrap_or_default();
    match e.count {
        0 | 1 => format!("{verb} {what}"),
        n => format!("{verb} {what} \u{d7}{n}"),
    }
}

pub struct ActivityFeed {
    area: Entity<TerminalArea>,
    window: WindowId,
    cache: Arc<Mutex<ActivityCache>>,
    /// The Session the entries belong to.
    session: String,
    /// The latest steps, oldest first.
    entries: Vec<ActivityEntry>,
    /// The last new step, or when the pointer was last over the log.
    active_at: Instant,
    hovered: bool,
    open: bool,
    /// The card last drawn had the steps, so a leaving card still has them.
    logged: bool,
    /// The terminal the log was opened on: with another one focused it closes.
    opened_on: Option<TerminalId>,
    focus: FocusHandle,
    prior: Option<FocusHandle>,
    scroll: ScrollHandle,
    /// The unseen warnings last drawn, by ID.
    warned: Vec<String>,
}

impl ActivityFeed {
    /// At `if this.open`: Never open together with the card panel.
    ///
    /// At `if changed || session != this.session`: Another Session took the focus: its steps are
    /// not these.
    pub fn new(area: Entity<TerminalArea>, window: WindowId, cx: &mut Context<Self>) -> Self {
        cx.observe(&area, |this, _, cx| {
            let area = this.area.read(cx);
            if this.open
                && (area.active_terminal(this.window) != this.opened_on
                    || (area.cards_open() && area.cards_window() == this.window))
            {
                this.close(cx);
            }
            let session = this.source(cx).map(|s| s.session).unwrap_or_default();
            let warned: Vec<String> = this
                .area
                .read(cx)
                .unseen_warnings(&session)
                .iter()
                .map(|w| w.id.clone())
                .collect();
            let changed = warned != this.warned;
            this.warned = warned;
            if changed || session != this.session {
                cx.notify();
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(EVERY).await;
                let Ok(job) = this.update(cx, |f, cx| (f.source(cx), Arc::clone(&f.cache))) else {
                    break;
                };
                let (source, cache) = job;
                let read = cx
                    .background_executor()
                    .spawn(async move {
                        let source = source?;
                        let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
                        let ctx = PathCtx::new(&source.cwd, &source.cwd);
                        let tracker = cache.refreshed(&source.session, &source.log, &ctx).ok()?;
                        let all = tracker.entries();
                        let latest = all[all.len().saturating_sub(STEPS)..].to_vec();
                        Some((source.session, latest))
                    })
                    .await;
                let applied = this.update(cx, |f, cx| f.apply(read, cx));
                if applied.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            area,
            window,
            cache: Arc::default(),
            session: String::new(),
            entries: Vec::new(),
            active_at: cx.background_executor().now(),
            hovered: false,
            open: false,
            logged: false,
            opened_on: None,
            focus: cx.focus_handle(),
            prior: None,
            scroll: ScrollHandle::new(),
            warned: Vec::new(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The focused Session has a step, so there is a log to open.
    pub fn has_steps(&self, cx: &gpui::App) -> bool {
        !self.entries.is_empty() && self.source(cx).is_some_and(|s| s.session == self.session)
    }

    /// A press of the Activity button: opens the log, or closes it.
    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            return self.dismiss(window, cx);
        }
        if !self.has_steps(cx) {
            return;
        }
        let id = self.window;
        self.area.update(cx, |a, acx| {
            if a.cards_open() && a.cards_window() == id {
                a.set_cards_open(false, acx);
            }
        });
        self.open = true;
        self.opened_on = self.area.read(cx).active_terminal(self.window);
        self.active_at = cx.background_executor().now();
        self.prior = window.focused(cx);
        window.focus(&self.focus, cx);
        self.scroll.scroll_to_bottom();
        cx.notify();
    }

    /// Closes on Esc or a second press: the keyboard goes back where it was.
    pub fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(prior) = self.prior.take() {
            window.focus(&prior, cx);
        }
        self.close(cx);
    }

    /// Closes without a window at hand; the next draw gives the keyboard back if it is here.
    ///
    /// At `self.hovered = false;`: A card that goes away never hears the pointer leave.
    fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        self.hovered = false;
        cx.notify();
    }

    /// The pinned warnings of the focused Session as (ID, words), and how many more are unseen.
    pub fn pinned(&self, cx: &gpui::App) -> (Vec<(String, String)>, usize) {
        let Some(source) = self.source(cx) else {
            return (Vec::new(), 0);
        };
        let area = self.area.read(cx);
        let (shown, more) = warnings_model::pinned(area.unseen_warnings(&source.session));
        let shown = shown
            .into_iter()
            .map(|w| (w.id.clone(), w.text(|id| area.session_name(id))))
            .collect();
        (shown, more)
    }

    /// The Session running in this window's focused terminal.
    fn source(&self, cx: &gpui::App) -> Option<Source> {
        let area = self.area.read(cx);
        let terminal = area.active_terminal(self.window)?;
        let record = area.session_in(terminal)?;
        Some(Source {
            session: record.id.clone(),
            log: area
                .dirs()
                .events_dir()
                .join(format!("{}.jsonl", record.id)),
            cwd: record.cwd.clone(),
        })
    }

    /// At `let live: HashSet<&str> = self`: Only the Sessions of open terminals are worth keeping.
    fn apply(&mut self, read: Option<(String, Vec<ActivityEntry>)>, cx: &mut Context<Self>) {
        let (session, entries) = read.unwrap_or_default();
        let now = cx.background_executor().now();
        if session != self.session || entries != self.entries {
            if session != self.session {
                self.open = false;
                self.logged = false;
                let live: HashSet<&str> = self
                    .area
                    .read(cx)
                    .sessions()
                    .iter()
                    .filter(|s| s.state != SessionState::Ended)
                    .map(|s| s.id.as_str())
                    .collect();
                if !self.session.is_empty() && !live.contains(self.session.as_str()) {
                    self.cache
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .forget(&self.session);
                }
            }
            self.session = session;
            self.entries = entries;
            self.active_at = now;
            self.scroll.scroll_to_bottom();
            cx.notify();
        }
        if self.open && !self.hovered && now.duration_since(self.active_at) >= IDLE_AFTER {
            self.close(cx);
        }
    }
}

impl Render for ActivityFeed {
    /// At `if !self.open`: Closed by time or by another terminal, with the keyboard still here.
    ///
    /// At `let entries: &[ActivityEntry] = if …`: The steps read may still be those of the Session
    /// focused before.
    ///
    /// At `let row_id = …`: By warning, so a row's state never passes to the one that moves up.
    ///
    /// At `cx.stop_propagation();`: Not also a click on the card, which opens it.
    ///
    /// At `if let Some(t) = terminal`: The last button is gone: typing goes to the terminal.
    ///
    /// At `let steps = if warned || !self.logged`: With warnings up the card stays, so the steps
    /// grow inside it; alone they are the card. Steps that were never opened stay collapsed, also
    /// while the warnings card leaves.
    ///
    /// At `let card = grow("activity-grow", show, true, …`: Called on every draw, so that the log
    /// also leaves behind its mask.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open
            && let Some(prior) = self.prior.take()
            && self.focus.is_focused(window)
        {
            window.focus(&prior, cx);
        }
        let current = self.source(cx).map(|s| s.session);
        let (pinned, more) = self.pinned(cx);
        let warned = !pinned.is_empty();
        if self.open {
            self.logged = true;
        } else if warned {
            self.logged = false;
        }
        let entries: &[ActivityEntry] = if current.as_ref() == Some(&self.session) {
            &self.entries
        } else {
            &[]
        };
        let show = warned || (self.open && !entries.is_empty());
        let theme = cx.theme().clone();
        let warnings: &[Warning] = current
            .as_ref()
            .and_then(|s| self.area.read(cx).digests().get(s))
            .map_or(&[], |d| &d.warnings);
        let triangle = || {
            Icon::empty()
                .path("icons/triangle-alert.svg")
                .xsmall()
                .text_color(theme.warning)
        };
        let row = |e: &ActivityEntry| {
            let marked = warnings_model::marks(e, warnings);
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(space::XS)
                .text_size(text::CAPTION)
                .when(e.subagent, |d| d.text_color(theme.muted_foreground))
                .when(marked, |d| d.text_color(theme.warning).child(triangle()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(line(e))),
                )
        };
        let steps = div()
            .id("activity-steps")
            .w_full()
            .max_h(px(260.0))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .children(entries.iter().map(row));
        let terminal = self.area.read(cx).active_terminal(self.window);
        let pins: Vec<_> = pinned
            .into_iter()
            .map(|(id, words)| {
                let area = self.area.clone();
                let session = current.clone().unwrap_or_default();
                let row_id = SharedString::from(format!("warning-{id}"));
                let seen_id = SharedString::from(format!("warning-seen-{id}"));
                let words = SharedString::from(words);
                let full = words.clone();
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(space::XS)
                    .child(div().flex_none().child(triangle()))
                    .child(
                        div()
                            .id(row_id)
                            .flex_1()
                            .min_w_0()
                            .line_clamp(3)
                            .text_size(text::CAPTION)
                            .text_color(theme.warning)
                            .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                            .child(words),
                    )
                    .child(
                        Button::new(seen_id)
                            .small()
                            .h(HIT_TARGET)
                            .label("Seen")
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                area.update(cx, |a, acx| {
                                    a.mark_warning_seen(&id, acx);
                                    if let Some(t) = terminal
                                        && a.unseen_warnings(&session).is_empty()
                                    {
                                        a.activate(t, acx);
                                    }
                                });
                            }),
                    )
            })
            .collect();
        let steps = if warned || !self.logged {
            expand("activity-expand", self.open, steps, window, cx).into_any_element()
        } else {
            steps.into_any_element()
        };
        let card = div()
            .id("activity-feed")
            .relative()
            .w(px(WIDTH))
            .flex()
            .flex_col()
            .px(space::SM)
            .py(space::XS)
            .rounded(radius::LG)
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .occlude()
            .when(self.open, |d| {
                d.key_context("KilnPanel")
                    .track_focus(&self.focus)
                    .on_action(
                        cx.listener(|this, _: &ClosePanel, window, cx| this.dismiss(window, cx)),
                    )
            })
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.hovered = *hovered;
                this.active_at = cx.background_executor().now();
            }))
            .children(pins)
            .children((more > 0).then(|| {
                div()
                    .text_size(text::CAPTION)
                    .text_color(theme.warning)
                    .child(format!("+{more}"))
            }))
            .child(steps)
            .child(paint_probe("activity-feed"));
        let card = grow("activity-grow", show, true, card, window, cx);
        div()
            .absolute()
            .right(space::MD)
            .bottom(space::SM)
            .children(card)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kiln_core::time::OffsetDateTime;

    #[test]
    fn a_step_reads_as_one_line() {
        let mut e = ActivityEntry {
            ts: OffsetDateTime::UNIX_EPOCH,
            last_ts: OffsetDateTime::UNIX_EPOCH,
            kind: ActivityKind::Edited,
            path: Some("src/a.rs".into()),
            detail: None,
            tool: "Edit".into(),
            subagent: false,
            count: 3,
        };
        assert_eq!(line(&e), "Edited src/a.rs \u{d7}3");
        e.kind = ActivityKind::Command;
        e.path = None;
        e.detail = Some("cargo test\n--all".into());
        e.count = 1;
        assert_eq!(line(&e), "Ran cargo test");
    }
}
