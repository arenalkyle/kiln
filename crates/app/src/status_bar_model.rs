//! The usage section of the status bar (pure, no GPUI): what it says about the plan limits,
//! today's use and the focused Claude Session, and what drops first when the bar is narrow.
//! A figure Claude Code did not report is simply not there.

use kiln_core::time::OffsetDateTime;
use kiln_core::usage::{Limit, SessionStatus, UsageReport, format_cost, format_tokens};

/// A meter at or above this is a warning.
pub const WARNING_AT: u32 = 75;
/// A meter at or above this is in danger.
pub const DANGER_AT: u32 = 90;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Normal,
    Warning,
    Danger,
}

pub fn level(percentage: u32) -> Level {
    match percentage {
        p if p >= DANGER_AT => Level::Danger,
        p if p >= WARNING_AT => Level::Warning,
        _ => Level::Normal,
    }
}

/// In display order: the focused Session, then the account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentKey {
    Model,
    Context,
    SessionCost,
    Lines,
    Cache,
    FiveHour,
    FiveHourReset,
    SevenDay,
    SevenDayReset,
    Spend,
    SpendReset,
    CostToday,
    TokensToday,
    TokensWeek,
}

impl SegmentKey {
    /// Higher stays longer. A reset time is lower than its meter, so it never stands alone.
    pub fn priority(self) -> u8 {
        match self {
            Self::FiveHour => 90,
            Self::Context => 85,
            Self::SevenDay => 80,
            Self::Spend => 65,
            Self::Model => 60,
            Self::FiveHourReset => 58,
            Self::CostToday => 50,
            Self::SevenDayReset => 45,
            Self::SessionCost => 40,
            Self::TokensToday => 35,
            Self::TokensWeek => 30,
            Self::SpendReset => 25,
            Self::Cache => 22,
            Self::Lines => 20,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub key: SegmentKey,
    pub text: String,
    /// Draw a meter filled this far (percent; over 100 is full).
    pub meter: Option<u32>,
    /// Colour of the text when it is a warning by itself (a meter has its own).
    pub level: Level,
    pub tooltip: Option<&'static str>,
}

/// How close to going cold an hour-long prompt cache is warned about.
const CACHE_WARNING_SECS: i64 = 10 * 60;
const CACHE_TOOLTIP: &str = "Time left on the prompt cache. The next message after it expires \
                             re-reads the whole conversation at full input price.";

/// "resets in 2h 14m", "resets in 3d 4h", "resets in 9m"; `None` once the time has passed.
pub fn resets_in(resets_at: i64, now: i64) -> Option<String> {
    let left = resets_at.checked_sub(now).filter(|s| *s > 0)?;
    // Rounded up, so that the last minute does not read as none.
    let minutes = (left + 59) / 60;
    let (days, hours, minutes) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
    let text = if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {minutes}m")
    } else {
        format!("{minutes}m")
    };
    Some(format!("resets in {text}"))
}

fn dollars(micros: u64) -> String {
    format_cost(micros).trim_start_matches('~').to_owned()
}

/// The section's parts. `session` is the focused Claude Session's latest statusline reading.
pub fn segments(
    report: &UsageReport,
    session: Option<&SessionStatus>,
    now: OffsetDateTime,
) -> Vec<Segment> {
    let mut out = Vec::new();
    let mut add = |key, text: String, meter| {
        out.push(Segment {
            key,
            text,
            meter,
            level: Level::Normal,
            tooltip: None,
        });
    };
    if let Some(s) = session {
        if let Some(model) = &s.model {
            add(SegmentKey::Model, model.clone(), None);
        }
        if let Some(p) = s.context_percentage {
            add(SegmentKey::Context, format!("context {p}%"), Some(p));
        }
        if let Some(cost) = s.cost_micros {
            let text = format!("session {}", format_cost(cost));
            add(SegmentKey::SessionCost, text, None);
        }
        if s.lines_added.is_some() || s.lines_removed.is_some() {
            let text = format!(
                "+{} \u{2212}{}",
                s.lines_added.unwrap_or(0),
                s.lines_removed.unwrap_or(0)
            );
            add(SegmentKey::Lines, text, None);
        }
    }
    let now = now.unix_timestamp();
    if let Some(cache) = session.and_then(|s| s.cache) {
        let left = cache.expires_at.map_or(0, |at| at.saturating_sub(now));
        let (text, level) = if left <= 0 {
            ("cache cold".to_owned(), Level::Normal)
        } else {
            let level = if cache.hour && left <= CACHE_WARNING_SECS {
                Level::Warning
            } else {
                Level::Normal
            };
            // Rounded up, so that the last minute does not read as none.
            (format!("cache {}m", (left + 59) / 60), level)
        };
        out.push(Segment {
            key: SegmentKey::Cache,
            text,
            meter: None,
            level,
            tooltip: Some(CACHE_TOOLTIP),
        });
    }
    let mut add = |key, text: String, meter| {
        out.push(Segment {
            key,
            text,
            meter,
            level: Level::Normal,
            tooltip: None,
        });
    };
    let spend_money = report.spend_amount.as_ref().map_or(String::new(), |a| {
        let period = a.period.as_ref().map_or(String::new(), |p| format!(" {p}"));
        format!(
            " ({} of {}{period})",
            dollars(a.used_micros),
            dollars(a.limit_micros)
        )
    });
    let mut limit = |key, reset_key, name: &str, extra: &str, limit: Option<Limit>| {
        let Some(l) = limit else { return };
        let p = l.used_percentage;
        add(key, format!("{name} {p}%{extra}"), Some(p));
        if let Some(text) = l.resets_at.and_then(|at| resets_in(at, now)) {
            add(reset_key, text, None);
        }
    };
    limit(
        SegmentKey::FiveHour,
        SegmentKey::FiveHourReset,
        "5h",
        "",
        report.limits.five_hour,
    );
    limit(
        SegmentKey::SevenDay,
        SegmentKey::SevenDayReset,
        "7d",
        "",
        report.limits.seven_day,
    );
    limit(
        SegmentKey::Spend,
        SegmentKey::SpendReset,
        "spend",
        &spend_money,
        report.limits.spend,
    );
    if report.cost.week > 0 {
        let text = format!("{} today", format_cost(report.cost.today));
        add(SegmentKey::CostToday, text, None);
    }
    if report.total.week.total() > 0 {
        let today = format_tokens(report.total.today.total());
        add(
            SegmentKey::TokensToday,
            format!("{today} tokens today"),
            None,
        );
        let week = format_tokens(report.total.week.total());
        add(SegmentKey::TokensWeek, format!("7d {week} tokens"), None);
    }
    out
}

/// Which of the `(priority, width)` items fit in `available`: the most important first, and
/// nothing less important than the first that does not fit.
pub fn fit(items: &[(u8, f32)], available: f32) -> Vec<bool> {
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by_key(|i| std::cmp::Reverse(items[*i].0));
    let mut shown = vec![false; items.len()];
    let mut used = 0.0;
    for i in order {
        used += items[i].1;
        if used > available {
            break;
        }
        shown[i] = true;
    }
    shown
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use kiln_core::usage::{Cost, Limits, Periods, PromptCache, SpendAmount, Tokens};

    fn at(secs: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(secs).unwrap()
    }

    #[test]
    fn meters_warn_and_then_alarm() {
        assert_eq!(level(74), Level::Normal);
        assert_eq!(level(75), Level::Warning);
        assert_eq!(level(89), Level::Warning);
        assert_eq!(level(90), Level::Danger);
        assert_eq!(level(130), Level::Danger);
    }

    #[test]
    fn time_until_reset_reads_in_two_units() {
        let say = |s: i64| resets_in(1000 + s, 1000);
        assert_eq!(say(2 * 3600 + 14 * 60).unwrap(), "resets in 2h 14m");
        assert_eq!(say(3 * 86_400 + 4 * 3600 + 5).unwrap(), "resets in 3d 4h");
        assert_eq!(say(1).unwrap(), "resets in 1m");
        assert_eq!(say(0), None);
        assert_eq!(say(-60), None);
    }

    #[test]
    fn everything_reported_is_said() {
        let limit = |p, at| {
            Some(Limit {
                used_percentage: p,
                resets_at: at,
            })
        };
        let tokens = Tokens {
            output: 1200,
            ..Tokens::default()
        };
        let report = UsageReport {
            limits: Limits {
                five_hour: limit(23, Some(1000 + 3600)),
                seven_day: limit(41, None),
                spend: limit(50, None),
            },
            spend_amount: Some(SpendAmount {
                used_micros: 5_000_000,
                limit_micros: 10_000_000,
                period: Some("daily".into()),
            }),
            cost: Cost {
                today: 3_100_000,
                week: 4_000_000,
            },
            total: Periods {
                today: tokens,
                window: tokens,
                week: tokens,
            },
            ..UsageReport::default()
        };
        let session = SessionStatus {
            model: Some("Opus".into()),
            context_percentage: Some(42),
            cost_micros: Some(1_250_000),
            lines_added: Some(7),
            lines_removed: None,
            cache: Some(PromptCache {
                expires_at: Some(1000 + 42 * 60),
                hour: true,
            }),
        };
        let got = segments(&report, Some(&session), at(1000));
        let texts: Vec<&str> = got.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "Opus",
                "context 42%",
                "session ~$1.25",
                "+7 \u{2212}0",
                "cache 42m",
                "5h 23%",
                "resets in 1h 0m",
                "7d 41%",
                "spend 50% ($5.00 of $10.00 daily)",
                "~$3.10 today",
                "1.2k tokens today",
                "7d 1.2k tokens",
            ]
        );
        assert_eq!(got[1].meter, Some(42));
    }

    #[test]
    fn the_prompt_cache_warns_before_it_goes_cold() {
        let say = |left: i64, hour| {
            let session = SessionStatus {
                cache: Some(PromptCache {
                    expires_at: Some(1000 + left),
                    hour,
                }),
                ..SessionStatus::default()
            };
            let got = segments(&UsageReport::default(), Some(&session), at(1000));
            (got[0].text.clone(), got[0].level)
        };
        assert_eq!(say(660, true), ("cache 11m".into(), Level::Normal));
        assert_eq!(say(600, true), ("cache 10m".into(), Level::Warning));
        assert_eq!(say(200, false), ("cache 4m".into(), Level::Normal));
        assert_eq!(say(0, true), ("cache cold".into(), Level::Normal));
    }

    #[test]
    fn nothing_reported_says_nothing() {
        let session = SessionStatus::default();
        assert!(segments(&UsageReport::default(), Some(&session), at(0)).is_empty());
    }

    #[test]
    fn the_least_important_drop_first() {
        let items = [(20, 10.0), (90, 50.0), (60, 30.0), (30, 5.0)];
        assert_eq!(fit(&items, 100.0), [true, true, true, true]);
        assert_eq!(fit(&items, 85.0), [false, true, true, true]);
        // The narrow last item does not jump the queue.
        assert_eq!(fit(&items, 70.0), [false, true, false, false]);
        assert_eq!(fit(&items, 10.0), [false; 4]);
    }
}
