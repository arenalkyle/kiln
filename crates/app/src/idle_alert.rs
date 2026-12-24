//! The idle alert (see [`kiln_core::idle`]): which Claude Sessions have had no message for the
//! time set in Settings. A conversation emptied by `/clear` has none to wait for. Checked on
//! every poll of the Session events.

use std::collections::HashMap;

use gpui::Context;
use kiln_core::idle::{IdleState, IdleWatch, cache_minutes_left, is_working, latest};
use kiln_core::notify::idle_message;
use kiln_core::session::SessionState;
use kiln_core::terminal::{Signal, TerminalId};
use kiln_core::time::OffsetDateTime;

use crate::session_bar::Launch;
use crate::sound::{self, Sound};
use crate::terminal_area::TerminalArea;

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
    ///
    /// At `if self.kind(id) != Launch::Claude`: A shell, also one whose Claude is gone, never
    /// alerts.
    ///
    /// At `let typed = terminal`: With hooks a message is a prompt they report; text typed and not
    /// sent is none. Without them what the user typed is the best there is.
    ///
    /// At `if !due.is_empty() && …`: One chime for all that fall due together.
    ///
    /// At `let cache_left = session.and_then(|s|`: Only a Session with Kiln's statusline says when
    /// its cache ends.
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
            let after = after.filter(|_| !hooks.is_some_and(|a| a.cleared));
            if entry.watch.check(activity, working, after, now) == IdleState::Due {
                due.push((id, session.map(|(s, _)| s)));
            }
            changed |= before != entry.watch.alerted();
        }
        if !due.is_empty() && Sound::Idle.enabled(&settings) {
            sound::play(Sound::Idle, cx);
        }
        let silent = Sound::Idle.enabled(&settings);
        for (id, session) in due {
            let cache_left = session.and_then(|s| {
                let file = self.dirs().statusline_dir().join(format!("{s}.json"));
                cache_minutes_left(&std::fs::read_to_string(file).ok()?, now)
            });
            self.send_notice(id, silent, cx, |number, folder| {
                idle_message(minutes, cache_left, number, folder)
            });
        }
        if changed {
            cx.notify();
        }
    }
}

fn time_of(minutes: u32) -> kiln_core::time::Duration {
    kiln_core::time::Duration::minutes(i64::from(minutes))
}
