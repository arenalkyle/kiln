//! Who is waiting on the user: the mark on a Session's entry in the Session bar and over its
//! terminal, and the status bar's "Needs you". A finished turn is not waiting; the idle alert
//! covers it.

use gpui::{Div, div, prelude::*, px, relative};
use kiln_core::attention::{SessionAttention, WaitKind};
use kiln_core::cards::{Card, CardKind};
use kiln_core::terminal::{AgentPhase, Signal, TerminalId};

use crate::session_bar::Launch;
use crate::terminal_area::TerminalArea;
use crate::tokens::{self, radius, space, text};

/// What a Session waits on the user for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitingFor {
    Permission,
    Answer,
    Decision,
}

impl WaitingFor {
    pub fn words(self) -> &'static str {
        match self {
            Self::Permission => "needs permission",
            Self::Answer => "has a question",
            Self::Decision => "has a decision for you",
        }
    }
}

/// What [`resolve`] takes a terminal for. A live one with a Session and no typed agent runs that
/// agent itself (started directly, or a wrapper not named `claude`), whatever `shown` says.
fn waiting_kind(shown: Launch, session: bool, alive: bool, phase: AgentPhase) -> Launch {
    if session && alive && phase == AgentPhase::None {
        Launch::Claude
    } else {
        shown
    }
}

/// The status report wins over the hook events; an open Decision card counts when neither says
/// the agent waits. `reported` is the last signal of a terminal that reports its status.
pub(crate) fn resolve(
    kind: Launch,
    reported: Option<Signal>,
    hooks: Option<&SessionAttention>,
    cards: &[Card],
    session: Option<&str>,
) -> Option<WaitingFor> {
    if kind != Launch::Claude {
        return None;
    }
    let live = match reported {
        Some(Signal::NeedsPermission) => Some(WaitingFor::Permission),
        Some(Signal::NeedsInput) => Some(WaitingFor::Answer),
        Some(_) => None,
        None => hooks.and_then(from_hooks),
    };
    live.or_else(|| {
        let session = session?;
        cards
            .iter()
            .any(|c| {
                c.kind == CardKind::Decision
                    && c.is_open()
                    && !c.put_aside
                    && c.session.as_ref().is_some_and(|s| s.to_string() == session)
            })
            .then_some(WaitingFor::Decision)
    })
}

/// At `WaitKind::Input => a`: The reminder that a turn ended is no activity, so it is newer than
/// the last one.
fn from_hooks(a: &SessionAttention) -> Option<WaitingFor> {
    let w = a.waiting.as_ref()?;
    match w.kind {
        WaitKind::Permission => Some(WaitingFor::Permission),
        WaitKind::Input => a
            .last_activity
            .is_some_and(|at| at >= w.since)
            .then_some(WaitingFor::Answer),
    }
}

impl TerminalArea {
    /// What the Session in terminal `id` waits on the user for.
    pub fn waiting_for(&self, id: TerminalId) -> Option<WaitingFor> {
        let terminal = self.service().get(id);
        let reports = terminal.as_ref().is_some_and(|t| t.reports_status());
        let session = self.session_in(id).map(|s| s.id.as_str());
        let kind = terminal.map_or(Launch::Shell, |t| {
            waiting_kind(
                self.kind(id),
                session.is_some(),
                t.is_alive(),
                t.agent_phase(),
            )
        });
        resolve(
            kind,
            self.idle.last_signal(id).filter(|_| reports),
            session.and_then(|s| self.attention().get(s)),
            self.cards(),
            session,
        )
    }
}

/// The border and the tag over a waiting terminal's pane. Takes no input. `beside` is the share
/// of the pane at the right that is not the terminal.
pub fn pane_mark(waiting: WaitingFor, dark: bool, top: f32, beside: f32) -> Div {
    let colour = tokens::waiting(dark);
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .border_2()
        .border_color(colour)
        .child(
            div()
                .absolute()
                .top(px(top))
                .right(relative(beside))
                .px(space::SM)
                .whitespace_nowrap()
                .rounded(radius::SM)
                .bg(colour)
                .text_color(tokens::on_waiting(dark))
                .text_size(text::CAPTION)
                .child(waiting.words()),
        )
}

#[cfg(test)]
mod tests {
    use kiln_core::attention::Waiting;
    use kiln_core::session::SessionId;
    use kiln_core::time::{Duration, OffsetDateTime};

    use super::*;

    fn hooks(kind: WaitKind, reminder: bool) -> SessionAttention {
        let since = OffsetDateTime::now_utc();
        SessionAttention {
            waiting: Some(Waiting {
                kind,
                message: String::new(),
                since,
            }),
            last_activity: Some(if reminder {
                since - Duration::minutes(1)
            } else {
                since
            }),
            ..SessionAttention::default()
        }
    }

    fn card() -> (Card, String) {
        let session = SessionId::generate();
        let mut card = Card::new(CardKind::Decision, "t", "w");
        let name = session.to_string();
        card.session = Some(session);
        (card, name)
    }

    /// At `assert_eq!`: Answered by its own report: stale hook events do not count.
    #[test]
    fn each_source_and_which_one_wins() {
        let (card, session) = card();
        let cards = [card];
        let s = Some(session.as_str());
        let asks = hooks(WaitKind::Permission, false);
        let of = |signal, hooks| resolve(Launch::Claude, signal, hooks, &cards, s);
        assert_eq!(
            of(Some(Signal::NeedsInput), Some(&asks)),
            Some(WaitingFor::Answer)
        );
        assert_eq!(
            of(Some(Signal::NeedsPermission), None),
            Some(WaitingFor::Permission)
        );
        assert_eq!(
            of(Some(Signal::Busy), Some(&asks)),
            Some(WaitingFor::Decision)
        );
        assert_eq!(of(None, Some(&asks)), Some(WaitingFor::Permission));
        let question = hooks(WaitKind::Input, false);
        assert_eq!(of(None, Some(&question)), Some(WaitingFor::Answer));
        assert_eq!(of(None, None), Some(WaitingFor::Decision));
    }

    #[test]
    fn a_finished_turn_a_put_aside_card_and_a_shell_do_not_wait() {
        let (mut card, session) = card();
        let s = Some(session.as_str());
        let reminded = hooks(WaitKind::Input, true);
        let idle = SessionAttention::default();
        let none = |signal, hooks, cards: &[Card]| {
            assert_eq!(resolve(Launch::Claude, signal, hooks, cards, s), None);
        };
        none(Some(Signal::Finished), None, &[]);
        none(None, Some(&reminded), &[]);
        none(None, Some(&idle), &[]);
        assert_eq!(
            resolve(
                Launch::Shell,
                Some(Signal::NeedsInput),
                None,
                std::slice::from_ref(&card),
                s
            ),
            None
        );
        card.put_aside = true;
        none(None, None, &[card]);
    }

    #[test]
    fn a_session_with_no_typed_agent_waits_and_an_exited_one_does_not() {
        let asks = hooks(WaitKind::Permission, false);
        let of = |session, alive, phase| {
            let kind = waiting_kind(Launch::Shell, session, alive, phase);
            resolve(kind, None, Some(&asks), &[], None)
        };
        assert_eq!(
            of(true, true, AgentPhase::None),
            Some(WaitingFor::Permission)
        );
        assert_eq!(of(true, true, AgentPhase::Exited), None);
        assert_eq!(of(true, false, AgentPhase::None), None);
        assert_eq!(of(false, true, AgentPhase::None), None);
    }
}
