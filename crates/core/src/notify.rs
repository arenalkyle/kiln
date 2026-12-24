//! When a desktop notification is due, and what it says. Pure: the app feeds it what each
//! terminal signals (see [`crate::terminal::Signal`]) or what the hook events say, and shows
//! what comes back. A notification names the Session's number and folder only, never a prompt
//! or file contents.

use std::time::{Duration, Instant};

use crate::attention::{SessionAttention, WaitKind};
use crate::terminal::Signal;

/// The same reason is not shown twice for one terminal within this long, whatever the program
/// reports in between.
const REPEAT_GAP: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Permission,
    Input,
    /// A bell: it wants the user, for an unknown reason.
    Attention,
    Finished,
    Failed,
    /// A new Decision card.
    Decision,
}

impl Reason {
    /// The reason a terminal signal stands for; `None` for [`Signal::Busy`].
    pub fn of(signal: Signal) -> Option<Self> {
        match signal {
            Signal::Busy => None,
            Signal::NeedsPermission => Some(Self::Permission),
            Signal::NeedsInput => Some(Self::Input),
            Signal::Finished => Some(Self::Finished),
            Signal::Failed => Some(Self::Failed),
            Signal::Bell => Some(Self::Attention),
        }
    }

    /// Whether it reports the end of a turn, which has its own Settings switch.
    pub fn is_finish(self) -> bool {
        matches!(self, Self::Finished)
    }
}

/// The title and text for the Session with `number`, working in `folder`.
pub fn message(reason: Reason, number: u32, folder: Option<&str>) -> (String, String) {
    let what = match reason {
        Reason::Permission => "needs your permission",
        Reason::Input => "is waiting for your answer",
        Reason::Attention => "wants your attention",
        Reason::Finished => "finished its turn",
        Reason::Failed => "stopped with an error",
        Reason::Decision => "has a decision for you",
    };
    (title(number, folder), format!("Claude {what}."))
}

/// The title and text of the idle alert, after `minutes` without a message. `cache_left` is how
/// many minutes Claude's prompt cache still lasts, when known.
pub fn idle_message(
    minutes: u32,
    cache_left: Option<u32>,
    number: u32,
    folder: Option<&str>,
) -> (String, String) {
    let unit = |n| if n == 1 { "minute" } else { "minutes" };
    let mut body = format!("Idle for {minutes} {}.", unit(minutes));
    if let Some(left) = cache_left {
        body.push_str(&format!(
            " The prompt cache expires in about {left} {}.",
            unit(left)
        ));
    }
    (title(number, folder), body)
}

fn title(number: u32, folder: Option<&str>) -> String {
    match folder.filter(|f| !f.is_empty()) {
        Some(folder) => format!("Session {number} \u{b7} {folder}"),
        None => format!("Session {number}"),
    }
}

/// What is due for one signal.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Due {
    /// A desktop notification: never for a terminal the user is looking at.
    pub toast: bool,
    /// A sound: also then.
    pub sound: bool,
}

/// One notification per transition of one terminal: after it wanted the user, nothing more is
/// due until it works again or the user types into it. Whether the user saw it then (and it was
/// not shown) makes no difference.
#[derive(Debug, Clone, Default)]
pub struct Gate {
    announced: Option<(Reason, Instant)>,
    shown: Option<(Reason, Instant)>,
    sounded: Option<(Reason, Instant)>,
}

impl Gate {
    /// The program works again.
    ///
    /// At `self.sounded`: Work since a prompt means the next prompt is another one, however soon.
    pub fn busy(&mut self) {
        self.announced = None;
        self.sounded
            .take_if(|(r, _)| matches!(r, Reason::Permission | Reason::Input));
    }

    /// The program wants the user. Says what is due; `looking` is whether the user has the
    /// terminal in front of them, `typed` when they last typed into it.
    ///
    /// At `let news = typed.is_some_and(|t| t > at)`: The work between two of these can be too
    /// short to be seen: a permission prompt is news after anything else, and a finished turn after
    /// a prompt or question.
    ///
    /// At `let answered = self`: Having typed since, the user answered the last prompt: this one is
    /// another.
    pub fn attention(
        &mut self,
        reason: Reason,
        looking: bool,
        typed: Option<Instant>,
        now: Instant,
    ) -> Due {
        if let Some((before, at)) = self.announced {
            let news = typed.is_some_and(|t| t > at)
                || (reason == Reason::Permission && before != Reason::Permission)
                || (reason == Reason::Finished
                    && matches!(before, Reason::Permission | Reason::Input));
            if !news {
                return Due::default();
            }
        }
        self.announced = Some((reason, now));
        let repeated = |last: Option<(Reason, Instant)>| {
            last.is_some_and(|(r, at)| r == reason && now.duration_since(at) < REPEAT_GAP)
        };
        let answered = self
            .sounded
            .is_some_and(|(_, at)| typed.is_some_and(|t| t > at));
        let sound = !repeated(self.sounded) || answered;
        if sound {
            self.sounded = Some((reason, now));
        }
        let toast = !looking && !repeated(self.shown);
        if toast {
            self.shown = Some((reason, now));
        }
        Due { toast, sound }
    }
}

/// The signals a Session's hook events stand for since `before`, for agents that report no
/// status themselves (Claude Code before 2.1.295).
///
/// At `let turned = !before.idle || now.last_prompt != …`: A whole turn can pass between two reads:
/// the new prompt shows it.
pub fn hook_signals(before: &SessionAttention, now: &SessionAttention) -> Option<Signal> {
    if let Some(w) = &now.waiting {
        let new = before
            .waiting
            .as_ref()
            .is_none_or(|b| b.since != w.since || b.kind != w.kind);
        return new.then_some(match w.kind {
            WaitKind::Permission => Signal::NeedsPermission,
            WaitKind::Input => Signal::NeedsInput,
        });
    }
    if now.idle {
        let turned = !before.idle || now.last_prompt != before.last_prompt;
        return turned.then_some(Signal::Finished);
    }
    (before.idle || before.waiting.is_some()).then_some(Signal::Busy)
}

#[cfg(test)]
mod tests {
    use time::OffsetDateTime;

    use super::*;
    use crate::attention::Waiting;

    #[test]
    fn one_notification_per_transition() {
        let t = Instant::now();
        let s = |n| t + Duration::from_secs(n);
        let mut g = Gate::default();
        assert!(g.attention(Reason::Permission, false, None, s(0)).toast);
        assert!(!g.attention(Reason::Permission, false, None, s(10)).toast);
        assert!(
            !g.attention(Reason::Attention, false, None, s(10)).toast,
            "bell"
        );
        g.busy();
        assert!(g.attention(Reason::Finished, false, None, s(20)).toast);
        assert!(
            !g.attention(Reason::Input, false, None, s(80)).toast,
            "idle prompt"
        );
        assert!(
            g.attention(Reason::Permission, false, None, s(90)).toast,
            "a prompt after a turn that was not seen"
        );
        assert!(
            g.attention(Reason::Attention, false, Some(s(95)), s(100))
                .toast,
            "typed since"
        );
    }

    #[test]
    fn what_the_user_saw_is_not_shown_later() {
        let t = Instant::now();
        let mut g = Gate::default();
        assert!(!g.attention(Reason::Finished, true, None, t).toast);
        assert!(
            !g.attention(Reason::Input, false, None, t + Duration::from_secs(60))
                .toast
        );
        g.busy();
        assert!(
            g.attention(Reason::Finished, false, None, t + Duration::from_secs(70))
                .toast
        );
    }

    #[test]
    fn a_turn_that_ends_right_after_a_prompt_is_finished() {
        let t = Instant::now();
        let mut g = Gate::default();
        assert!(g.attention(Reason::Permission, false, None, t).toast);
        assert!(
            g.attention(Reason::Finished, false, None, t + Duration::from_secs(2))
                .toast
        );
        assert!(
            !g.attention(Reason::Finished, false, None, t + Duration::from_secs(20))
                .toast
        );
    }

    #[test]
    fn a_flapping_program_does_not_spam() {
        let t = Instant::now();
        let mut g = Gate::default();
        assert!(g.attention(Reason::Permission, false, None, t).toast);
        g.busy();
        assert!(
            !g.attention(Reason::Permission, false, None, t + Duration::from_secs(1))
                .toast
        );
        g.busy();
        assert!(
            g.attention(Reason::Permission, false, None, t + Duration::from_secs(9))
                .toast
        );
    }

    #[test]
    fn the_text_names_the_session_and_folder_only() {
        let (title, body) = message(Reason::Permission, 3, Some("kiln"));
        assert_eq!(title, "Session 3 \u{b7} kiln");
        assert_eq!(body, "Claude needs your permission.");
        assert_eq!(message(Reason::Finished, 1, None).0, "Session 1");
    }

    #[test]
    fn a_prompt_in_front_of_the_user_still_sounds_once() {
        let t = Instant::now();
        let s = |n| t + Duration::from_secs(n);
        let mut g = Gate::default();
        let due = g.attention(Reason::Permission, true, None, s(0));
        assert_eq!((due.toast, due.sound), (false, true));
        assert!(
            !g.attention(Reason::Permission, false, None, s(9)).sound,
            "the same prompt"
        );
        assert!(
            g.attention(Reason::Permission, true, Some(s(10)), s(11))
                .sound,
            "the next one"
        );
        g.busy();
        assert!(
            g.attention(Reason::Permission, true, Some(s(12)), s(13))
                .sound,
            "answered, so another"
        );
    }

    #[test]
    fn each_prompt_after_work_sounds_however_soon() {
        let t = Instant::now();
        let mut g = Gate::default();
        assert!(g.attention(Reason::Permission, true, None, t).sound);
        g.busy();
        assert!(
            g.attention(Reason::Permission, true, None, t + Duration::from_secs(1))
                .sound
        );
    }

    #[test]
    fn the_idle_text_names_the_session_and_folder_only() {
        let (title, body) = idle_message(50, None, 2, Some("kiln"));
        assert_eq!(title, "Session 2 \u{b7} kiln");
        assert_eq!(body, "Idle for 50 minutes.");
        assert_eq!(
            idle_message(50, Some(10), 2, None).1,
            "Idle for 50 minutes. The prompt cache expires in about 10 minutes."
        );
        assert_eq!(
            idle_message(1, Some(1), 2, None).1,
            "Idle for 1 minute. The prompt cache expires in about 1 minute."
        );
    }

    #[test]
    fn hook_events_signal_on_edges() {
        let at = OffsetDateTime::UNIX_EPOCH;
        let start = SessionAttention::default();
        let working = SessionAttention {
            idle: false,
            last_prompt: Some(at),
            ..start.clone()
        };
        let asking = SessionAttention {
            waiting: Some(Waiting {
                kind: WaitKind::Permission,
                message: String::new(),
                since: at,
            }),
            ..working.clone()
        };
        let done = SessionAttention {
            idle: true,
            ..working.clone()
        };
        assert_eq!(hook_signals(&start, &start), None);
        assert_eq!(hook_signals(&start, &working), Some(Signal::Busy));
        assert_eq!(
            hook_signals(&working, &asking),
            Some(Signal::NeedsPermission)
        );
        assert_eq!(hook_signals(&asking, &asking), None);
        assert_eq!(hook_signals(&asking, &working), Some(Signal::Busy));
        assert_eq!(hook_signals(&working, &done), Some(Signal::Finished));
        assert_eq!(hook_signals(&done, &done), None);
        assert_eq!(
            hook_signals(&start, &done),
            Some(Signal::Finished),
            "a quick turn"
        );
    }
}
