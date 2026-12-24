//! The one warning about the 5-hour limit: when it is due and what it says.

use crate::usage::Limits;

/// The share of the 5-hour limit that is warned about.
const WARN_AT: u32 = 80;

/// What has been warned about. Lives as long as the run, so the first reading after a start
/// counts too.
#[derive(Debug, Clone, Default)]
pub struct LimitAlert {
    /// The reset of the window warned for, if its reading named one; `None` before a warning.
    warned: Option<Option<i64>>,
}

impl LimitAlert {
    /// The percentage to warn about, once per 5-hour window: again only for another reset time,
    /// or, when readings name none, after one fell under 80. A reading whose reset has passed by
    /// `now` (Unix seconds) counts for nothing.
    pub fn check(&mut self, limits: &Limits, now: i64) -> Option<u32> {
        let limit = limits.five_hour?;
        if limit.resets_at.is_some_and(|at| at <= now) {
            return None;
        }
        if limit.used_percentage < WARN_AT {
            if limit.resets_at.is_none() {
                self.warned = None;
            }
            return None;
        }
        let due = match (self.warned, limit.resets_at) {
            (None, _) => true,
            (Some(Some(warned)), Some(at)) => warned != at,
            (Some(_), _) => false,
        };
        if due || limit.resets_at.is_some() {
            self.warned = Some(limit.resets_at);
        }
        due.then_some(limit.used_percentage)
    }
}

/// The warning's two lines: how much is used, and when it resets (empty without a reset time
/// still to come).
///
/// At `let minutes = left.saturating_add(59) / 60;`: Rounded up, so that the last minute does not
/// read as none.
pub fn message(used: u32, resets_at: Option<i64>, now: i64) -> (String, String) {
    let title = format!("{used}% of the 5-hour limit used");
    let left = resets_at
        .map(|at| at.saturating_sub(now))
        .filter(|s| *s > 0);
    let body = left.map_or_else(String::new, |left| {
        let minutes = left.saturating_add(59) / 60;
        match (minutes / 60, minutes % 60) {
            (0, m) => format!("Resets in {m} min"),
            (h, 0) => format!("Resets in {h} h"),
            (h, m) => format!("Resets in {h} h {m} min"),
        }
    });
    (title, body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::Limit;

    fn five_hour(used_percentage: u32, resets_at: Option<i64>) -> Limits {
        Limits {
            five_hour: Some(Limit {
                used_percentage,
                resets_at,
            }),
            ..Limits::default()
        }
    }

    #[test]
    fn due_from_80_once_per_window() {
        let mut a = LimitAlert::default();
        assert_eq!(a.check(&Limits::default(), 0), None);
        assert_eq!(a.check(&five_hour(79, Some(100)), 0), None);
        assert_eq!(a.check(&five_hour(80, Some(100)), 0), Some(80));
        assert_eq!(a.check(&five_hour(95, Some(100)), 1), None);
        assert_eq!(a.check(&five_hour(10, Some(100)), 2), None);
        assert_eq!(a.check(&five_hour(90, Some(100)), 3), None);
        assert_eq!(a.check(&five_hour(81, Some(200)), 101), Some(81));
        assert_eq!(
            LimitAlert::default().check(&five_hour(85, None), 0),
            Some(85)
        );
    }

    #[test]
    fn a_passed_reset_counts_for_nothing() {
        let mut a = LimitAlert::default();
        assert_eq!(a.check(&five_hour(90, Some(100)), 100), None);
        assert_eq!(a.check(&five_hour(90, Some(200)), 100), Some(90));
    }

    #[test]
    fn without_a_reset_time_it_is_due_again_after_a_fall() {
        let mut a = LimitAlert::default();
        assert_eq!(a.check(&five_hour(81, None), 0), Some(81));
        assert_eq!(a.check(&five_hour(99, None), 0), None);
        assert_eq!(a.check(&five_hour(79, None), 0), None);
        assert_eq!(a.check(&five_hour(80, None), 0), Some(80));
        assert_eq!(a.check(&five_hour(80, Some(100)), 0), None);
        assert_eq!(a.check(&five_hour(80, None), 0), None);
    }

    #[test]
    fn the_words() {
        let body = |left: i64| message(82, Some(1000 + left), 1000).1;
        assert_eq!(message(82, None, 0).0, "82% of the 5-hour limit used");
        assert_eq!(body(80 * 60), "Resets in 1 h 20 min");
        assert_eq!(body(7200), "Resets in 2 h");
        assert_eq!(body(1), "Resets in 1 min");
        assert_eq!(body(0), "");
        assert_eq!(message(82, None, 0).1, "");
    }
}
