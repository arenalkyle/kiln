//! The idle alert: a Claude Session nobody has sent a message to for a while. Pure: the app
//! says when the Session was last active and whether it is working, and passes `now`.

use serde_json::Value;
use time::{Duration, OffsetDateTime};

use crate::attention::SessionAttention;
use crate::terminal::Signal;

/// The latest of the times a Session was active at: its start, what its hooks and terminal
/// report, what the user sent.
pub fn latest(
    start: OffsetDateTime,
    others: impl IntoIterator<Item = OffsetDateTime>,
) -> OffsetDateTime {
    others.into_iter().fold(start, OffsetDateTime::max)
}

/// Whether Claude works now. `reported` is the last status signal of a terminal whose program
/// reports its status, which is more exact than the hooks (an interrupted turn ends no hook).
/// A Claude with neither is never known to work.
pub fn is_working(reported: Option<Signal>, hooks: Option<&SessionAttention>) -> bool {
    match (reported, hooks) {
        (Some(signal), _) => signal == Signal::Busy,
        (None, Some(a)) => !a.idle && a.waiting.is_none(),
        (None, None) => false,
    }
}

/// The longest a prompt cache is said to last: an hour, with room for clocks that disagree.
const CACHE_AT_MOST: Duration = Duration::minutes(65);

/// How many minutes (rounded up) the prompt cache of a statusline snapshot (`statusline/*.json`,
/// see `docs/FORMATS.md`) still lasts at `now`. `None` when it says nothing, has expired or
/// makes no sense.
pub fn cache_minutes_left(snapshot: &str, now: OffsetDateTime) -> Option<u32> {
    let snapshot: Value = serde_json::from_str(snapshot.trim()).ok()?;
    let cache = snapshot.get("payload")?.get("prompt_cache")?;
    if cache.get("warm").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    let expires = cache.get("expires_at")?.as_i64()?;
    let left = expires.checked_sub(now.unix_timestamp())?;
    if left <= 0 || left > CACHE_AT_MOST.whole_seconds() {
        return None;
    }
    u32::try_from((left + 59) / 60).ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleState {
    Quiet,
    /// It just became overdue: notify and play the sound, this once.
    Due,
    /// Overdue and already announced: it stays marked.
    Alerted,
}

/// The idle alert of one Session. It announces once per idle period: a new activity time (or
/// work) starts the next one.
#[derive(Debug, Clone, Default)]
pub struct IdleWatch {
    /// The activity last seen, and when the count runs from: the same, unless the clock was set
    /// back behind it.
    seen: Option<(OffsetDateTime, OffsetDateTime)>,
    alerted: bool,
}

impl IdleWatch {
    pub fn alerted(&self) -> bool {
        self.alerted
    }

    /// `after` is how long without activity makes it overdue; `None` turns the alert off.
    /// Time asleep counts, so an alert that fell due then is raised on wake.
    pub fn check(
        &mut self,
        activity: OffsetDateTime,
        working: bool,
        after: Option<Duration>,
        now: OffsetDateTime,
    ) -> IdleState {
        let Some(after) = after else {
            *self = Self::default();
            return IdleState::Quiet;
        };
        if working {
            *self = Self::default();
            return IdleState::Quiet;
        }
        let since = match self.seen {
            Some((seen, since)) if seen == activity => since,
            _ => {
                self.alerted = false;
                activity
            }
        };
        let since = since.min(now);
        self.seen = Some((activity, since));
        if self.alerted {
            IdleState::Alerted
        } else if now - since >= after {
            self.alerted = true;
            IdleState::Due
        } else {
            IdleState::Quiet
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attention::{WaitKind, Waiting};

    fn at(minutes: i64) -> OffsetDateTime {
        OffsetDateTime::UNIX_EPOCH + Duration::days(100) + Duration::minutes(minutes)
    }

    const AFTER: Option<Duration> = Some(Duration::minutes(50));

    /// At `assert_eq!(w.check(at(52), false, AFTER, at(52)), …`: A new message ends it; the next
    /// period is announced again.
    #[test]
    fn announces_once_per_idle_period() {
        let mut w = IdleWatch::default();
        assert_eq!(w.check(at(0), false, AFTER, at(49)), IdleState::Quiet);
        assert_eq!(w.check(at(0), false, AFTER, at(50)), IdleState::Due);
        assert_eq!(w.check(at(0), false, AFTER, at(51)), IdleState::Alerted);
        assert_eq!(w.check(at(52), false, AFTER, at(52)), IdleState::Quiet);
        assert_eq!(w.check(at(52), false, AFTER, at(102)), IdleState::Due);
    }

    #[test]
    fn a_working_session_is_never_idle() {
        let mut w = IdleWatch::default();
        assert_eq!(w.check(at(0), true, AFTER, at(500)), IdleState::Quiet);
        assert_eq!(w.check(at(0), false, AFTER, at(500)), IdleState::Due);
        assert_eq!(w.check(at(0), true, AFTER, at(501)), IdleState::Quiet);
        assert!(!w.alerted());
    }

    #[test]
    fn a_long_sleep_alerts_once_on_wake() {
        let mut w = IdleWatch::default();
        assert_eq!(w.check(at(0), false, AFTER, at(1)), IdleState::Quiet);
        assert_eq!(w.check(at(0), false, AFTER, at(600)), IdleState::Due);
        assert_eq!(w.check(at(0), false, AFTER, at(601)), IdleState::Alerted);
    }

    /// At `assert_eq!(w.check(at(100), false, AFTER, …`: Back by two hours: the count runs from
    /// here, not from two hours ahead.
    ///
    /// At `assert_eq!(w.check(at(-499), false, AFTER, …`: A message stamped by the earlier clock is
    /// still new.
    #[test]
    fn a_clock_set_back_neither_stalls_nor_repeats() {
        let mut w = IdleWatch::default();
        assert_eq!(w.check(at(100), false, AFTER, at(110)), IdleState::Quiet);
        assert_eq!(w.check(at(100), false, AFTER, at(-10)), IdleState::Quiet);
        assert_eq!(w.check(at(100), false, AFTER, at(40)), IdleState::Due);
        assert_eq!(w.check(at(100), false, AFTER, at(-500)), IdleState::Alerted);
        assert_eq!(w.check(at(-499), false, AFTER, at(-499)), IdleState::Quiet);
    }

    #[test]
    fn off_clears_the_alert() {
        let mut w = IdleWatch::default();
        assert_eq!(w.check(at(0), false, AFTER, at(60)), IdleState::Due);
        assert_eq!(w.check(at(0), false, None, at(61)), IdleState::Quiet);
        assert!(!w.alerted());
    }

    #[test]
    fn the_cache_time_comes_from_a_snapshot_that_makes_sense() {
        let now = at(0);
        let t = now.unix_timestamp();
        let left = |cache: &str| {
            let line = format!(r#"{{"v":1,"payload":{{"prompt_cache":{cache}}}}}"#);
            cache_minutes_left(&line, now)
        };
        let at_in = |s: i64| format!(r#"{{"warm":true,"ttl":"1h","expires_at":{}}}"#, t + s);
        assert_eq!(left(&at_in(600)), Some(10));
        assert_eq!(left(&at_in(61)), Some(2));
        assert_eq!(left(&at_in(0)), None, "expired");
        assert_eq!(left(&at_in(86_400)), None, "odd");
        assert_eq!(
            left(&format!(r#"{{"warm":false,"expires_at":{}}}"#, t + 600)),
            None
        );
        assert_eq!(left(r#"{"expires_at":"soon"}"#), None);
        assert_eq!(left("null"), None);
        assert_eq!(cache_minutes_left("not json", now), None);
    }

    #[test]
    fn the_latest_activity_counts() {
        assert_eq!(latest(at(1), []), at(1));
        assert_eq!(latest(at(1), [at(7), at(3)]), at(7));
    }

    #[test]
    fn working_is_what_the_terminal_reports_else_the_hooks() {
        let turn = SessionAttention {
            idle: false,
            ..SessionAttention::default()
        };
        let asking = SessionAttention {
            waiting: Some(Waiting {
                kind: WaitKind::Permission,
                message: String::new(),
                since: at(0),
            }),
            ..turn.clone()
        };
        assert!(is_working(None, Some(&turn)));
        assert!(!is_working(None, Some(&asking)));
        assert!(!is_working(None, Some(&SessionAttention::default())));
        assert!(!is_working(Some(Signal::Finished), Some(&turn)));
        assert!(is_working(Some(Signal::Busy), None));
        assert!(!is_working(None, None));
    }
}
