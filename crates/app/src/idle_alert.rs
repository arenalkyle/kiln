//! The idle alert (see [`kiln_core::idle`]): which Claude Sessions have had no message for the
//! time set in Settings, and how their entry in the Session bar blinks. Checked on every poll of
//! the Session events.

use std::collections::HashMap;
use std::time::Duration;

use gpui::{AnyElement, Context, Task, div, prelude::*, px};
use gpui_component::Theme;
use kiln_core::idle::{IdleState, IdleWatch, cache_minutes_left, is_working, latest};
use kiln_core::notify::idle_message;
use kiln_core::session::SessionState;
use kiln_core::terminal::{Signal, TerminalId};
use kiln_core::time::OffsetDateTime;

use crate::session_bar::Launch;
use crate::sound::{self, Sound};
use crate::terminal_area::TerminalArea;
use crate::tokens::alert_red;
use crate::tokens::radius;

/// Half of the blink's period: about 1 Hz.
const BLINK: Duration = Duration::from_millis(500);

#[derive(Default)]
struct Entry {
    watch: IdleWatch,
    /// When Claude was first seen in the terminal: where the count starts without a message.
    first_seen: Option<OffsetDateTime>,
    /// The last status signal the terminal gave, and when.
    signal: Option<(Signal, OffsetDateTime)>,
}

/// What [`TerminalArea`] keeps for this.
#[derive(Default)]
pub struct IdleAlerts {
    entries: HashMap<TerminalId, Entry>,
    /// Steps the blink while something is alerted.
    blink: Option<Task<()>>,
    /// The blink's dark half.
    dark: bool,
}

impl IdleAlerts {
    pub fn forget(&mut self, id: TerminalId) {
        self.entries.remove(&id);
    }

    /// A terminal signalled.
    pub fn signalled(&mut self, id: TerminalId, signal: Signal) {
        self.entries.entry(id).or_default().signal = Some((signal, OffsetDateTime::now_utc()));
    }

    /// The last status signal terminal `id` gave.
    pub fn last_signal(&self, id: TerminalId) -> Option<Signal> {
        self.entries.get(&id)?.signal.map(|(signal, _)| signal)
    }

    fn any(&self) -> bool {
        self.entries.values().any(|e| e.watch.alerted())
    }
}

impl TerminalArea {
    /// Whether the idle alert of terminal `id` is up.
    pub fn idle_alerting(&self, id: TerminalId) -> bool {
        self.idle
            .entries
            .get(&id)
            .is_some_and(|e| e.watch.alerted())
    }

    /// Raises and clears the idle alerts as of `now`.
    pub fn check_idle(&mut self, now: OffsetDateTime, cx: &mut Context<Self>) {
        let Some(settings) = self.settings() else {
            return;
        };
        let minutes = settings.idle_alert_minutes;
        let after = (minutes > 0).then(|| time_of(minutes));
        let ids: Vec<TerminalId> = self.numbers().list().into_iter().map(|(_, t)| t).collect();
        let mut due = Vec::new();
        let mut changed = false;
        for id in ids {
            // A shell, also one whose Claude is gone, never alerts.
            if self.kind(id) != Launch::Claude {
                if let Some(e) = self.idle.entries.get_mut(&id) {
                    changed |= e.watch.alerted();
                    e.watch = IdleWatch::default();
                    e.first_seen = None;
                }
                continue;
            }
            let session = self
                .sessions()
                .iter()
                .find(|s| {
                    s.state != SessionState::Ended
                        && self.session_terminal(&s.id).is_some_and(|(_, t)| t == id)
                })
                .map(|s| (s.id.clone(), s.started_at));
            let hooks = session
                .as_ref()
                .and_then(|(s, _)| self.attention().get(s))
                .filter(|a| a.last_event.is_some())
                .cloned();
            let hooks = hooks.as_ref();
            let terminal = self.service().get(id);
            let entry = self.idle.entries.entry(id).or_default();
            let started = session.as_ref().map(|(_, at)| *at);
            let start = started.unwrap_or(*entry.first_seen.get_or_insert(now));
            let reported = entry
                .signal
                .filter(|_| terminal.as_ref().is_some_and(|t| t.reports_status()));
            // With hooks a message is a prompt they report; text typed and not sent is none.
            // Without them what the user typed is the best there is.
            let typed = terminal
                .filter(|_| hooks.is_none())
                .and_then(|t| t.text_inputs().last().map(|i| i.at));
            let activity = latest(
                start,
                [
                    hooks.and_then(|a| a.last_activity),
                    entry.signal.map(|(_, at)| at),
                    typed,
                ]
                .into_iter()
                .flatten(),
            );
            let working = is_working(reported.map(|(s, _)| s), hooks);
            let before = entry.watch.alerted();
            if entry.watch.check(activity, working, after, now) == IdleState::Due {
                due.push((id, session.map(|(s, _)| s)));
            }
            changed |= before != entry.watch.alerted();
        }
        // One chime for all that fall due together.
        if !due.is_empty() && Sound::Idle.enabled(&settings) {
            sound::play(Sound::Idle, cx);
        }
        let silent = Sound::Idle.enabled(&settings);
        for (id, session) in due {
            // Only a Session with Kiln's statusline says when its cache ends.
            let cache_left = session.and_then(|s| {
                let file = self.dirs().statusline_dir().join(format!("{s}.json"));
                cache_minutes_left(&std::fs::read_to_string(file).ok()?, now)
            });
            self.send_notice(id, silent, cx, |number, folder| {
                idle_message(minutes, cache_left, number, folder)
            });
        }
        self.start_blink(cx);
        if changed {
            cx.notify();
        }
    }

    fn start_blink(&mut self, cx: &mut Context<Self>) {
        if !self.idle.any() || self.idle.blink.is_some() || cx.reduce_motion() {
            return;
        }
        self.idle.blink = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(BLINK).await;
                let on = this.update(cx, |a, cx| {
                    let on = a.idle.any() && !cx.reduce_motion();
                    a.idle.dark = on && !a.idle.dark;
                    if !on {
                        a.idle.blink = None;
                    }
                    cx.notify();
                    on
                });
                if !on.unwrap_or(false) {
                    break;
                }
            }
        }));
    }
}

fn time_of(minutes: u32) -> kiln_core::time::Duration {
    kiln_core::time::Duration::minutes(i64::from(minutes))
}

/// The red ring and left edge over an alerted terminal's entry in the Session bar; `None` while
/// it is not alerted or the blink is in its dark half. Takes no input.
pub fn overlay(
    area: &TerminalArea,
    id: TerminalId,
    kind: Launch,
    theme: &Theme,
) -> Option<AnyElement> {
    if !area.idle_alerting(id) || area.idle.dark {
        return None;
    }
    let ring = div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .border_2()
        .border_color(alert_red(theme.is_dark()))
        .map(|d| match kind {
            Launch::Claude => d.rounded_full(),
            Launch::Shell => d.rounded(radius::SM),
        });
    let edge = div()
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .w(px(4.0))
        .bg(alert_red(theme.is_dark()))
        .rounded(radius::SM);
    Some(
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(ring)
            .child(edge)
            .into_any_element(),
    )
}
