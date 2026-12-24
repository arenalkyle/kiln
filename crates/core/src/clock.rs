//! How long a Session has been in its current phase: working, waiting or done. Derived from
//! [`SessionAttention`], never stored.

use time::OffsetDateTime;

use crate::attention::{SessionAttention, WaitKind};
use crate::session::{SessionRecord, SessionState};

/// What the agent of a Session is doing for the clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Working,
    /// A permission or a question is shown.
    Waiting,
    /// The turn is over.
    Done,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Done => "done",
        }
    }
}

/// A phase and the moment it began.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clock {
    pub phase: Phase,
    pub since: OffsetDateTime,
}

/// The clock of a Session, or `None` when its conversation has no prompt yet (also after
/// `/clear`) or its phase has no start time.
///
/// Working counts from the last prompt, or from the end of the last wait when that is later.
///
/// At `let waiting = state`: Claude Code's reminder that it waits for input follows a finished
/// turn: that is done.
pub fn of(state: &SessionAttention) -> Option<Clock> {
    let prompt = state.last_prompt.filter(|_| !state.cleared)?;
    let waiting = state
        .waiting
        .as_ref()
        .filter(|w| !(state.idle && w.kind == WaitKind::Input));
    if let Some(w) = waiting {
        return Some(Clock {
            phase: Phase::Waiting,
            since: w.since,
        });
    }
    if state.idle {
        return state.idle_since.map(|since| Clock {
            phase: Phase::Done,
            since,
        });
    }
    let since = state.wait_ended.map_or(prompt, |ended| ended.max(prompt));
    Some(Clock {
        phase: Phase::Working,
        since,
    })
}

/// [`of`] for the Session `record`. An ended Session is done, since its turn ended or, when it was
/// cut off mid-turn (killed, so no hook said so), since the Session ended.
pub fn of_record(record: &SessionRecord, state: &SessionAttention) -> Option<Clock> {
    let clock = of(state)?;
    if record.state != SessionState::Ended || clock.phase == Phase::Done {
        return Some(clock);
    }
    let since = record.ended_at.or(record.last_event_at)?;
    Some(Clock {
        phase: Phase::Done,
        since,
    })
}

/// The clock as text: "working 12 min", "waiting 3 min", "done 2 h ago". Under a minute it is
/// "working just now" and so on. Whole minutes, then whole hours, so it does not flicker. A clock
/// ahead of `now` counts as just started.
pub fn text(clock: Clock, now: OffsetDateTime) -> String {
    let phase = clock.phase.as_str();
    let secs = (now - clock.since).whole_seconds().max(0);
    let (amount, ago) = if secs < 60 {
        ("just now".to_owned(), false)
    } else if secs < 3600 {
        (format!("{} min", secs / 60), true)
    } else {
        (format!("{} h", secs / 3600), true)
    };
    match clock.phase {
        Phase::Done if ago => format!("{phase} {amount} ago"),
        _ => format!("{phase} {amount}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attention::Waiting;
    use time::macros::datetime;

    fn at(sec: u32) -> OffsetDateTime {
        datetime!(2026-12-21 10:00:00 UTC) + time::Duration::seconds(i64::from(sec))
    }

    fn prompted() -> SessionAttention {
        SessionAttention {
            last_prompt: Some(at(0)),
            idle: false,
            ..SessionAttention::default()
        }
    }

    #[test]
    fn a_cleared_conversation_has_no_clock() {
        let s = SessionAttention {
            cleared: true,
            idle: true,
            idle_since: Some(at(5)),
            ..prompted()
        };
        assert_eq!(of(&s), None);
    }

    #[test]
    fn no_prompt_means_no_clock() {
        let s = SessionAttention::default();
        assert_eq!(of(&s), None);
        let waiting = SessionAttention {
            waiting: Some(Waiting {
                kind: crate::attention::WaitKind::Permission,
                message: String::new(),
                since: at(5),
            }),
            ..SessionAttention::default()
        };
        assert_eq!(of(&waiting), None);
    }

    #[test]
    fn working_counts_from_the_prompt_or_a_later_wait_end() {
        let s = prompted();
        assert_eq!(
            of(&s),
            Some(Clock {
                phase: Phase::Working,
                since: at(0)
            })
        );
        let after_wait = SessionAttention {
            wait_ended: Some(at(30)),
            ..prompted()
        };
        assert_eq!(of(&after_wait).map(|c| c.since), Some(at(30)));
        let before_prompt = SessionAttention {
            wait_ended: Some(at(0)),
            last_prompt: Some(at(40)),
            ..prompted()
        };
        assert_eq!(of(&before_prompt).map(|c| c.since), Some(at(40)));
    }

    #[test]
    fn a_wait_shows_waiting_and_the_turn_end_shows_done() {
        let waiting = SessionAttention {
            waiting: Some(Waiting {
                kind: crate::attention::WaitKind::Permission,
                message: String::new(),
                since: at(10),
            }),
            ..prompted()
        };
        assert_eq!(
            of(&waiting),
            Some(Clock {
                phase: Phase::Waiting,
                since: at(10)
            })
        );
        let done = SessionAttention {
            idle: true,
            idle_since: Some(at(20)),
            ..prompted()
        };
        assert_eq!(
            of(&done),
            Some(Clock {
                phase: Phase::Done,
                since: at(20)
            })
        );
        let done_without_end = SessionAttention {
            idle: true,
            ..prompted()
        };
        assert_eq!(of(&done_without_end), None);
    }

    /// At `assert_eq!(text(c(Phase::Working, 100), at(0)), …`: A clock ahead of now (clocks that go
    /// backwards) never goes negative.
    #[test]
    fn wording_at_the_edges() {
        let c = |phase, sec| Clock {
            phase,
            since: at(sec),
        };
        assert_eq!(text(c(Phase::Working, 0), at(0)), "working just now");
        assert_eq!(text(c(Phase::Working, 0), at(59)), "working just now");
        assert_eq!(text(c(Phase::Working, 0), at(60)), "working 1 min");
        assert_eq!(text(c(Phase::Waiting, 0), at(180)), "waiting 3 min");
        assert_eq!(text(c(Phase::Done, 0), at(59 * 60)), "done 59 min ago");
        assert_eq!(text(c(Phase::Done, 0), at(60 * 60)), "done 1 h ago");
        assert_eq!(text(c(Phase::Done, 0), at(2 * 3600 + 59)), "done 2 h ago");
        assert_eq!(text(c(Phase::Done, 0), at(0)), "done just now");
        assert_eq!(text(c(Phase::Working, 100), at(0)), "working just now");
    }
}
