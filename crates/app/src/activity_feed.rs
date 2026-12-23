//! The activity feed (19.2): a small card at the bottom right of a window with what the focused
//! Session's agent last did, read from its event log (see [`kiln_core::activity`]). It is hidden
//! while there is nothing to show, fades when nothing new happens, and a click grows the older
//! steps out of it. The Session's unseen warnings are pinned above the steps (22.2); while there
//! is one it neither hides nor fades.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{Context, Entity, IntoElement, Render, SharedString, Window, div, prelude::*, px};
use gpui_component::button::Button;
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme, Icon, Sizable};
use kiln_core::activity::{ActivityCache, ActivityEntry, ActivityKind, PathCtx};
use kiln_core::session::SessionState;
use kiln_core::warnings::Warning;
use kiln_core::windows::WindowId;

use crate::motion::{expand, settle};
use crate::terminal_area::TerminalArea;
use crate::tokens::{HIT_TARGET, radius, space, text};
use crate::ui::paint_probe;
use crate::warnings_model;

/// How often the focused Session's log is looked at (inside the Doherty threshold).
const EVERY: Duration = Duration::from_millis(300);
/// With nothing new for this long the feed fades.
const IDLE_AFTER: Duration = Duration::from_secs(8);
const IDLE_OPACITY: f32 = 0.35;
/// Steps shown closed, and in all when open.
const CLOSED: usize = 3;
const OPEN: usize = 30;
const WIDTH: f32 = 300.0;

/// What to read: a Session, its log and its folder.
struct Source {
    session: String,
    log: PathBuf,
    cwd: String,
}

/// "Edited src/a.rs ×3".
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
    // A command can have several lines.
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
    changed_at: Instant,
    idle: bool,
    hovered: bool,
    open: bool,
    /// The unseen warnings last drawn, by ID.
    warned: Vec<String>,
}

impl ActivityFeed {
    pub fn new(area: Entity<TerminalArea>, window: WindowId, cx: &mut Context<Self>) -> Self {
        cx.observe(&area, |this, _, cx| {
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
            // Another Session took the focus: its steps are not these.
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
                        let latest = all[all.len().saturating_sub(OPEN)..].to_vec();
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
            changed_at: Instant::now(),
            idle: false,
            hovered: false,
            open: false,
            warned: Vec::new(),
        }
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

    fn apply(&mut self, read: Option<(String, Vec<ActivityEntry>)>, cx: &mut Context<Self>) {
        let (session, entries) = read.unwrap_or_default();
        let changed = session != self.session || entries != self.entries;
        if changed {
            if session != self.session {
                self.open = false;
                // Only the Sessions of open terminals are worth keeping.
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
            self.changed_at = Instant::now();
        }
        let idle = self.changed_at.elapsed() >= IDLE_AFTER;
        if changed || idle != self.idle {
            self.idle = idle;
            cx.notify();
        }
    }
}

impl Render for ActivityFeed {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.source(cx).map(|s| s.session);
        let (pinned, more) = self.pinned(cx);
        // The steps read may still be those of the Session focused before.
        let entries: &[ActivityEntry] = if current.as_ref() == Some(&self.session) {
            &self.entries
        } else {
            &[]
        };
        if entries.is_empty() && pinned.is_empty() {
            return div().into_any_element();
        }
        let quiet = self.idle && !self.hovered && !self.open && pinned.is_empty();
        let opacity = settle(
            "activity-fade",
            if quiet { IDLE_OPACITY } else { 1.0 },
            window,
            cx,
        );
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
        let rows: Vec<_> = entries.iter().map(row).collect();
        let terminal = self.area.read(cx).active_terminal(self.window);
        let pins: Vec<_> = pinned
            .into_iter()
            .map(|(id, words)| {
                let area = self.area.clone();
                let session = current.clone().unwrap_or_default();
                // By warning, so a row's state never passes to the one that moves up.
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
                                // Not also a click on the card, which opens it.
                                cx.stop_propagation();
                                area.update(cx, |a, acx| {
                                    a.mark_warning_seen(&id, acx);
                                    // The last button is gone: typing goes to the terminal.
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
        let mut older_rows = rows;
        let latest = older_rows.split_off(older_rows.len().saturating_sub(CLOSED));
        let older = div()
            .id("activity-older")
            .w_full()
            .max_h(px(260.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .children(older_rows);
        let older = expand("activity-expand", self.open, older, window, cx);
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
            .opacity(opacity)
            .occlude()
            .cursor_pointer()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.hovered = *hovered;
                cx.notify();
            }))
            .on_click(cx.listener(|this, _, _, cx| {
                this.open = !this.open;
                this.changed_at = Instant::now();
                this.idle = false;
                cx.notify();
            }))
            .children(pins)
            .children((more > 0).then(|| {
                div()
                    .text_size(text::CAPTION)
                    .text_color(theme.warning)
                    .child(format!("+{more}"))
            }))
            .child(older)
            .children(latest)
            .child(paint_probe("activity-feed"));
        div()
            .absolute()
            .right(space::MD)
            .bottom(space::SM)
            .child(card)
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
