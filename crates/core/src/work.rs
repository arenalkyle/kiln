//! What a terminal is busy with, for keeping the computer awake and for asking before closing.

use crate::attention::SessionAttention;
use crate::idle::is_working;
use crate::terminal::Signal;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Work {
    /// A Claude that works now.
    Working,
    /// Claude runs, but is idle or waits for the user.
    AgentOpen,
    /// A shell with a child process.
    Command,
    Nothing,
}

impl Work {
    /// `claude` is whether the terminal is Claude now, `child` whether its shell has a child
    /// process; `reported` and `hooks` are as for [`is_working`].
    pub fn of(
        claude: bool,
        reported: Option<Signal>,
        hooks: Option<&SessionAttention>,
        child: bool,
    ) -> Self {
        if claude {
            if is_working(reported, hooks) {
                Self::Working
            } else {
                Self::AgentOpen
            }
        } else if child {
            Self::Command
        } else {
            Self::Nothing
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_case() {
        let turn = SessionAttention {
            idle: false,
            ..SessionAttention::default()
        };
        let idle = SessionAttention {
            idle: true,
            ..SessionAttention::default()
        };
        for child in [false, true] {
            assert_eq!(Work::of(true, None, Some(&turn), child), Work::Working);
            assert_eq!(
                Work::of(true, Some(Signal::Busy), None, child),
                Work::Working
            );
            assert_eq!(Work::of(true, None, Some(&idle), child), Work::AgentOpen);
            assert_eq!(
                Work::of(true, Some(Signal::Finished), Some(&turn), child),
                Work::AgentOpen
            );
            assert_eq!(Work::of(true, None, None, child), Work::AgentOpen);
        }
        assert_eq!(
            Work::of(false, Some(Signal::Busy), Some(&turn), true),
            Work::Command
        );
        assert_eq!(Work::of(false, None, None, false), Work::Nothing);
    }
}
