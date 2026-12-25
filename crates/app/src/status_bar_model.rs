//! The usage section of the status bar (pure, no GPUI): what it says about the plan limits,
//! spend, today's tokens and models and the focused Claude Session, in which group, and what
//! drops first when the bar is narrow.
//! A figure Claude Code did not report is simply not there.

use kiln_core::time::OffsetDateTime;
use kiln_core::usage::{Limit, SessionStatus, Tokens, UsageReport, format_cost, format_tokens};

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

/// Which theme colour a piece of the bar is written in: one per section, so they can be told
/// apart. Context goes by its level and a model by its family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// The account's name, in the text colour; its own colour is the edge before it.
    Account,
    /// The chips that count cards and Tickets.
    Status,
    FiveHour,
    SevenDay,
    Spend,
    /// Cost today and the Session's cost.
    Cost,
    Tokens,
    Cache,
    Lines,
    Fable,
    Opus,
    Sonnet,
    Haiku,
    /// Any other model.
    OtherModel,
    /// Green, amber and red: context by its meter, the others when they warn.
    Level(Level),
}

/// The family of a model ID or name.
pub fn model_tone(model: &str) -> Tone {
    let model = model.to_ascii_lowercase();
    [
        ("fable", Tone::Fable),
        ("opus", Tone::Opus),
        ("sonnet", Tone::Sonnet),
        ("haiku", Tone::Haiku),
    ]
    .into_iter()
    .find_map(|(family, tone)| model.contains(family).then_some(tone))
    .unwrap_or(Tone::OtherModel)
}

/// In display order. [`SegmentKey::group`] says which belong together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentKey {
    /// Whose figures the others are, with more than one account.
    Account,
    NoFigures,
    FiveHour,
    SevenDay,
    Spend,
    CostToday,
    SessionCost,
    TokensToday,
    Models,
    Context,
    Cache,
    Lines,
}

/// What can be switched off, by its name in Settings `status_bar_hidden` and on the page. What
/// needs the user and the card button are not here: they always show.
pub const ITEMS: [(&str, &str); 12] = [
    ("five_hour", "5h limit"),
    ("seven_day", "7d limit"),
    ("spend", "Spend"),
    ("cost_today", "Cost today"),
    ("tokens", "Tokens today"),
    ("model", "Model"),
    ("context", "Context"),
    ("cache", "Cache time"),
    ("lines", "Lines changed"),
    ("checks", "Check button"),
    ("activity", "Activity button"),
    ("running", "Running processes"),
];

/// Whether the item `name` is not switched off.
pub fn is_shown(hidden: &[String], name: &str) -> bool {
    !hidden.iter().any(|h| h == name)
}

/// The segments whose item is not switched off.
pub fn visible(mut segments: Vec<Segment>, hidden: &[String]) -> Vec<Segment> {
    segments.retain(|s| s.key.item().is_none_or(|name| is_shown(hidden, name)));
    segments
}

pub fn with_account(segments: Vec<Segment>, hidden: &[String], account: Segment) -> Vec<Segment> {
    let figures = segments
        .iter()
        .any(|s| matches!(s.key.group(), Group::Limits | Group::Spend | Group::Tokens));
    let mut out = visible(segments, hidden);
    if !figures {
        let none = part("no figures yet");
        out.insert(0, Segment::new(SegmentKey::NoFigures, vec![none]));
    }
    out.insert(0, account);
    out
}

/// The groups of the bar, a rule between those that show anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Limits,
    Spend,
    Tokens,
    Models,
    Rest,
}

/// How long a box's reset time stays: it drops before the tokens, never before its box.
pub const RESET_PRIORITY: u8 = 40;

impl SegmentKey {
    /// Its name in [`ITEMS`]; the focused Session's cost has no switch.
    pub fn item(self) -> Option<&'static str> {
        match self {
            Self::FiveHour => Some("five_hour"),
            Self::SevenDay => Some("seven_day"),
            Self::Spend => Some("spend"),
            Self::CostToday => Some("cost_today"),
            Self::SessionCost | Self::Account | Self::NoFigures => None,
            Self::TokensToday => Some("tokens"),
            Self::Models => Some("model"),
            Self::Context => Some("context"),
            Self::Cache => Some("cache"),
            Self::Lines => Some("lines"),
        }
    }

    /// Higher stays longer.
    pub fn priority(self) -> u8 {
        match self {
            Self::Account => 115,
            Self::NoFigures => 105,
            Self::FiveHour => 110,
            Self::Context => 100,
            Self::SevenDay => 90,
            Self::Spend => 80,
            Self::Cache => 70,
            Self::CostToday => 60,
            Self::TokensToday => 50,
            Self::Models => 30,
            Self::SessionCost => 20,
            Self::Lines => 10,
        }
    }

    pub fn group(self) -> Group {
        match self {
            Self::Account | Self::NoFigures | Self::FiveHour | Self::SevenDay => Group::Limits,
            Self::Spend | Self::CostToday | Self::SessionCost => Group::Spend,
            Self::TokensToday => Group::Tokens,
            Self::Models => Group::Models,
            Self::Context | Self::Cache | Self::Lines => Group::Rest,
        }
    }

    /// The colour of its text at `level`. A model has its family's instead ([`Part::model`]).
    pub fn tone(self, level: Level) -> Tone {
        if self == Self::Context || level != Level::Normal {
            return Tone::Level(level);
        }
        match self {
            Self::Account | Self::NoFigures => Tone::Account,
            Self::FiveHour => Tone::FiveHour,
            Self::SevenDay => Tone::SevenDay,
            Self::Spend => Tone::Spend,
            Self::CostToday | Self::SessionCost => Tone::Cost,
            Self::TokensToday => Tone::Tokens,
            Self::Models => Tone::OtherModel,
            Self::Cache => Tone::Cache,
            Self::Lines => Tone::Lines,
            Self::Context => Tone::Level(level),
        }
    }

    /// Drawn with a border round its label, meter, percentage and reset time.
    pub fn boxed(self) -> bool {
        matches!(self, Self::FiveHour | Self::SevenDay | Self::Spend)
    }
}

/// A piece of a segment with its own tooltip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub text: String,
    pub tooltip: Option<String>,
    /// A model's family colour, over its segment's.
    pub model: Option<Tone>,
}

fn part(text: impl Into<String>) -> Part {
    Part {
        text: text.into(),
        tooltip: None,
        model: None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub key: SegmentKey,
    /// A box's label and value; the three token counts; the focused Session's model.
    pub parts: Vec<Part>,
    /// Draw a meter filled this far (percent; over 100 is full), after a box's label.
    pub meter: Option<u32>,
    /// How full the context is, or a warning the text is by itself (a limit's meter has its own).
    pub level: Level,
    /// A box's time until reset, dropped before the box is.
    pub reset: Option<String>,
    /// The account's colour by name, for the edge before its name; the first account has none.
    pub colour: Option<String>,
}

impl Segment {
    fn new(key: SegmentKey, parts: Vec<Part>) -> Self {
        Self {
            key,
            parts,
            meter: None,
            level: Level::Normal,
            reset: None,
            colour: None,
        }
    }

    /// Whose figures follow, put before them once there is more than one account.
    pub fn account(name: String, colour: Option<String>) -> Self {
        let mut name = part(name);
        name.tooltip = Some("The account these figures are for".to_owned());
        Self {
            colour,
            ..Self::new(SegmentKey::Account, vec![name])
        }
    }

    /// The parts in one line, without the reset time.
    pub fn text(&self) -> String {
        let parts: Vec<&str> = self.parts.iter().map(|p| p.text.as_str()).collect();
        parts.join(" ")
    }
}

const EFFICIENCY_TOOLTIP: &str =
    "Cache reads as a share of all input tokens (input + cache write + cache read).";

/// "claude-opus-5-6" as "Opus 5.6"; an ID of another shape is left as it is.
pub fn short_model(id: &str) -> String {
    let Some(rest) = id.strip_prefix("claude-") else {
        return id.to_owned();
    };
    let (numbers, words): (Vec<&str>, Vec<&str>) = rest
        .split('-')
        .partition(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    let version: Vec<&str> = numbers.into_iter().filter(|n| n.len() <= 2).collect();
    let [family] = words[..] else {
        return id.to_owned();
    };
    let mut chars = family.chars();
    let Some(first) = chars.next() else {
        return id.to_owned();
    };
    let name = format!("{}{}", first.to_uppercase(), chars.as_str());
    if version.is_empty() {
        name
    } else {
        format!("{name} {}", version.join("."))
    }
}

/// "91%": the share of [`Tokens::efficiency`].
pub fn percent_of(tokens: &Tokens) -> Option<String> {
    tokens.efficiency().map(|e| format!("{:.0}%", e * 100.0))
}

fn token_parts(today: &Tokens) -> Vec<Part> {
    let mut input = part(format!("\u{2191} in {}", format_tokens(today.input_all())));
    input.tooltip = Some(format!(
        "Input {} \u{b7} cache write {} \u{b7} cache read {}",
        format_tokens(today.input),
        format_tokens(today.cache_creation),
        format_tokens(today.cache_read)
    ));
    let output = part(format!("\u{2193} out {}", format_tokens(today.output)));
    let mut parts = vec![input, output];
    if let Some(share) = percent_of(today) {
        let mut cached = part(format!("{share} cached"));
        cached.tooltip = Some(EFFICIENCY_TOOLTIP.to_owned());
        parts.push(cached);
    }
    parts
}

/// The focused Session's model, by its ID or else its name; `None` before it is known.
fn model_part(session: Option<&SessionStatus>) -> Option<Part> {
    let s = session?;
    let (text, tooltip, tone) = match (&s.model_id, &s.model) {
        (Some(id), _) => (
            short_model(id),
            format!("{id}: the focused Session's model"),
            model_tone(id),
        ),
        (None, Some(name)) => (
            name.clone(),
            "The focused Session's model".to_owned(),
            model_tone(name),
        ),
        (None, None) => return None,
    };
    Some(Part {
        text,
        tooltip: Some(tooltip),
        model: Some(tone),
    })
}

/// How close to going cold an hour-long prompt cache is warned about.
const CACHE_WARNING_SECS: i64 = 10 * 60;
const CACHE_TOOLTIP: &str = "Time left on the prompt cache. The next message after it expires \
                             re-reads the whole conversation at full input price.";

/// "resets in 2h 14m", "resets in 3d 4h", "resets in 9m"; `None` once the time has passed.
///
/// At `let minutes = (left + 59) / 60;`: Rounded up, so that the last minute does not read as none.
pub fn resets_in(resets_at: i64, now: i64) -> Option<String> {
    let left = resets_at.checked_sub(now).filter(|s| *s > 0)?;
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

/// The section's segments, in display order. `session` is the focused Claude Session's latest
/// statusline reading.
///
/// At `(format!("cache {}m", (left + 59) / 60), level)`: Rounded up, so that the last minute does
/// not read as none.
pub fn segments(
    report: &UsageReport,
    session: Option<&SessionStatus>,
    now: OffsetDateTime,
) -> Vec<Segment> {
    let now = now.unix_timestamp();
    let mut out = Vec::new();
    let spend_money = report.spend_amount.as_ref().map_or(String::new(), |a| {
        let period = a.period.as_ref().map_or(String::new(), |p| format!(" {p}"));
        format!(
            " ({} of {}{period})",
            dollars(a.used_micros),
            dollars(a.limit_micros)
        )
    });
    let limit = |key, name: &str, extra: &str, limit: Option<Limit>| {
        limit.map(|l| {
            let p = l.used_percentage;
            Segment {
                meter: Some(p),
                reset: l.resets_at.and_then(|at| resets_in(at, now)),
                ..Segment::new(key, vec![part(name), part(format!("{p}%{extra}"))])
            }
        })
    };
    let limits = report.limits;
    out.extend(limit(SegmentKey::FiveHour, "5h", "", limits.five_hour));
    out.extend(limit(SegmentKey::SevenDay, "7d", "", limits.seven_day));
    out.extend(limit(
        SegmentKey::Spend,
        "spend",
        &spend_money,
        limits.spend,
    ));
    if report.cost.week > 0 {
        let text = format!("{} today", format_cost(report.cost.today));
        out.push(Segment::new(SegmentKey::CostToday, vec![part(text)]));
    }
    if let Some(cost) = session.and_then(|s| s.cost_micros) {
        let text = format!("session {}", format_cost(cost));
        out.push(Segment::new(SegmentKey::SessionCost, vec![part(text)]));
    }
    if report.total.today.total() > 0 {
        out.push(Segment::new(
            SegmentKey::TokensToday,
            token_parts(&report.total.today),
        ));
    }
    if let Some(model) = model_part(session) {
        out.push(Segment::new(SegmentKey::Models, vec![model]));
    }
    let Some(s) = session else {
        return out;
    };
    if let Some(p) = s.context_percentage {
        out.push(Segment {
            meter: Some(p),
            level: level(p),
            ..Segment::new(SegmentKey::Context, vec![part(format!("context {p}%"))])
        });
    }
    if let Some(cache) = s.cache {
        let left = cache.expires_at.map_or(0, |at| at.saturating_sub(now));
        let (text, level) = if left <= 0 {
            ("cache cold".to_owned(), Level::Normal)
        } else {
            let level = if cache.hour && left <= CACHE_WARNING_SECS {
                Level::Warning
            } else {
                Level::Normal
            };
            (format!("cache {}m", (left + 59) / 60), level)
        };
        let mut text = part(text);
        text.tooltip = Some(CACHE_TOOLTIP.to_owned());
        out.push(Segment {
            level,
            ..Segment::new(SegmentKey::Cache, vec![text])
        });
    }
    if s.lines_added.is_some() || s.lines_removed.is_some() {
        let text = format!(
            "+{} \u{2212}{}",
            s.lines_added.unwrap_or(0),
            s.lines_removed.unwrap_or(0)
        );
        out.push(Segment::new(SegmentKey::Lines, vec![part(text)]));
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
    use kiln_core::usage::{Cost, Limits, Periods, PromptCache, SpendAmount};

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

    /// At `assert_eq!(K::Context.tone(level(50)), …`: Context is green until its meter warns.
    #[test]
    fn every_section_has_its_own_colour() {
        use SegmentKey as K;
        let keys = [
            K::FiveHour,
            K::SevenDay,
            K::Spend,
            K::CostToday,
            K::TokensToday,
            K::Cache,
            K::Lines,
        ];
        let tones: Vec<Tone> = keys.iter().map(|k| k.tone(Level::Normal)).collect();
        for (i, tone) in tones.iter().enumerate() {
            assert!(
                *tone != Tone::Status && !tones[i + 1..].contains(tone),
                "{tone:?}"
            );
        }
        assert_eq!(K::SessionCost.tone(Level::Normal), Tone::Cost);
        assert_eq!(K::Cache.tone(Level::Warning), Tone::Level(Level::Warning));
        assert_eq!(K::Context.tone(level(50)), Tone::Level(Level::Normal));
        assert_eq!(K::Context.tone(level(75)), Tone::Level(Level::Warning));
        assert_eq!(K::Context.tone(level(90)), Tone::Level(Level::Danger));
    }

    #[test]
    fn a_model_is_coloured_by_family() {
        assert_eq!(model_tone("claude-fable-5-2"), Tone::Fable);
        assert_eq!(model_tone("claude-opus-5-6"), Tone::Opus);
        assert_eq!(model_tone("Sonnet 5.6"), Tone::Sonnet);
        assert_eq!(model_tone("claude-haiku-5-5"), Tone::Haiku);
        assert_eq!(model_tone("gpt-9"), Tone::OtherModel);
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

    fn periods(input: u64, output: u64, cache_read: u64) -> Periods {
        let tokens = Tokens {
            input,
            output,
            cache_read,
            cache_creation: 0,
        };
        Periods {
            today: tokens,
            window: tokens,
            week: tokens,
        }
    }

    fn full() -> (UsageReport, SessionStatus) {
        let limit = |p, at| {
            Some(Limit {
                used_percentage: p,
                resets_at: at,
            })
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
            total: periods(100, 1200, 900),
            models: [("claude-opus-5-6".to_owned(), periods(100, 1200, 900))].into(),
            ..UsageReport::default()
        };
        let session = SessionStatus {
            model: Some("Opus".into()),
            model_id: Some("claude-opus-5-6".into()),
            context_percentage: Some(42),
            context_tokens: None,
            model_arg: None,
            cost_micros: Some(1_250_000),
            lines_added: Some(7),
            lines_removed: None,
            cache: Some(PromptCache {
                expires_at: Some(1000 + 42 * 60),
                hour: true,
            }),
        };
        (report, session)
    }

    #[test]
    fn everything_reported_is_said_group_by_group() {
        let (report, session) = full();
        let got = segments(&report, Some(&session), at(1000));
        let texts: Vec<String> = got.iter().map(Segment::text).collect();
        assert_eq!(
            texts,
            [
                "5h 23%",
                "7d 41%",
                "spend 50% ($5.00 of $10.00 daily)",
                "~$3.10 today",
                "session ~$1.25",
                "\u{2191} in 1k \u{2193} out 1.2k 90% cached",
                "Opus 5.6",
                "context 42%",
                "cache 42m",
                "+7 \u{2212}0",
            ]
        );
        let mut groups: Vec<Group> = got.iter().map(|s| s.key.group()).collect();
        groups.dedup();
        use Group::{Limits as L, Models, Rest, Spend, Tokens as T};
        assert_eq!(groups, [L, Spend, T, Models, Rest]);
        assert_eq!(got[0].reset.as_deref(), Some("resets in 1h 0m"));
        assert_eq!(got[1].reset, None);
        assert_eq!(got[0].meter, Some(23));
    }

    #[test]
    fn the_token_counts_explain_themselves() {
        let (report, _) = full();
        let got = segments(&report, None, at(1000));
        let tokens = got.iter().find(|s| s.key == SegmentKey::TokensToday);
        let tips: Vec<Option<&str>> = tokens
            .unwrap()
            .parts
            .iter()
            .map(|p| p.tooltip.as_deref())
            .collect();
        assert_eq!(
            tips,
            [
                Some("Input 100 \u{b7} cache write 0 \u{b7} cache read 900"),
                None,
                Some(EFFICIENCY_TOOLTIP),
            ]
        );
    }

    #[test]
    fn models_read_by_short_name_and_others_as_they_are() {
        assert_eq!(short_model("claude-opus-5-6"), "Opus 5.6");
        assert_eq!(short_model("claude-haiku-4-5-20251001"), "Haiku 4.5");
        assert_eq!(short_model("claude-3-5-sonnet-20241022"), "Sonnet 3.5");
        assert_eq!(short_model("claude-fable-5"), "Fable 5");
        assert_eq!(short_model("unknown"), "unknown");
        assert_eq!(short_model("gpt-9"), "gpt-9");
        assert_eq!(short_model("claude-"), "claude-");
    }

    #[test]
    fn only_the_focused_sessions_model_is_named() {
        let report = UsageReport {
            models: [
                ("claude-opus-5-6".to_owned(), periods(0, 50, 0)),
                ("claude-sonnet-5-6".to_owned(), periods(0, 40, 0)),
            ]
            .into(),
            ..UsageReport::default()
        };
        let named = |session: Option<SessionStatus>| {
            segments(&report, session.as_ref(), at(0))
                .into_iter()
                .filter(|s| s.key == SegmentKey::Models)
                .map(|s| s.text())
                .collect::<Vec<_>>()
        };
        assert!(named(None).is_empty(), "a shell");
        assert!(
            named(Some(SessionStatus::default())).is_empty(),
            "not known"
        );
        let by_id = SessionStatus {
            model_id: Some("claude-haiku-5-5".into()),
            model: Some("Haiku".into()),
            ..SessionStatus::default()
        };
        assert_eq!(named(Some(by_id)), ["Haiku 5.5"]);
        let by_name = SessionStatus {
            model: Some("Opus".into()),
            ..SessionStatus::default()
        };
        assert_eq!(named(Some(by_name)), ["Opus"]);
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
            (got[0].text(), got[0].level)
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

    /// At `let order =`: Lines first, then down to the 5-hour box.
    #[test]
    fn a_narrow_bar_drops_parts_in_the_agreed_order() {
        use SegmentKey as K;
        let order = [
            K::Lines.priority(),
            K::SessionCost.priority(),
            K::Models.priority(),
            RESET_PRIORITY,
            K::TokensToday.priority(),
            K::CostToday.priority(),
            K::Cache.priority(),
            K::Spend.priority(),
            K::SevenDay.priority(),
            K::Context.priority(),
            K::FiveHour.priority(),
        ];
        assert!(order.windows(2).all(|p| p[0] < p[1]), "{order:?}");
        let items: Vec<(u8, f32)> = order.iter().map(|p| (*p, 10.0)).collect();
        for kept in 0..=items.len() {
            #[allow(clippy::cast_precision_loss)]
            let shown = fit(&items, 10.0 * kept as f32);
            let want: Vec<bool> = (0..items.len()).map(|i| i >= items.len() - kept).collect();
            assert_eq!(shown, want, "{kept} fit");
        }
    }

    #[test]
    fn a_switched_off_item_is_left_out_of_fit_and_groups() {
        use SegmentKey as K;
        let all = [
            K::FiveHour,
            K::CostToday,
            K::SessionCost,
            K::TokensToday,
            K::Context,
        ]
        .map(|key| Segment::new(key, vec![part("x")]));
        let hidden = vec!["cost_today".to_owned(), "tokens".to_owned()];
        let got = visible(all.to_vec(), &hidden);
        let keys: Vec<K> = got.iter().map(|s| s.key).collect();
        assert_eq!(keys, [K::FiveHour, K::SessionCost, K::Context]);
        let items: Vec<(u8, f32)> = got.iter().map(|s| (s.key.priority(), 10.0)).collect();
        assert_eq!(fit(&items, 30.0), [true; 3]);
        let mut groups: Vec<Group> = got.iter().map(|s| s.key.group()).collect();
        groups.dedup();
        assert_eq!(groups, [Group::Limits, Group::Spend, Group::Rest]);
        for key in [K::FiveHour, K::Lines, K::Cache] {
            let name = key.item().expect("an item");
            assert!(ITEMS.iter().any(|(id, _)| *id == name), "{name}");
        }
    }

    /// At `assert_eq!(fit(&items, 70.0), [false, true, …`: The narrow last item does not jump the
    /// queue.
    #[test]
    fn the_least_important_drop_first() {
        let items = [(20, 10.0), (90, 50.0), (60, 30.0), (30, 5.0)];
        assert_eq!(fit(&items, 100.0), [true, true, true, true]);
        assert_eq!(fit(&items, 85.0), [false, true, true, true]);
        assert_eq!(fit(&items, 70.0), [false, true, false, false]);
        assert_eq!(fit(&items, 10.0), [false; 4]);
    }

    #[test]
    fn an_account_without_figures_says_so() {
        let account = || Segment::account("Work".to_owned(), None);
        let got = with_account(Vec::new(), &[], account());
        let keys: Vec<SegmentKey> = got.iter().map(|s| s.key).collect();
        assert_eq!(keys, [SegmentKey::Account, SegmentKey::NoFigures]);
        assert_eq!(got[1].text(), "no figures yet");

        let five = Segment::new(SegmentKey::FiveHour, vec![part("5h")]);
        let got = with_account(vec![five], &[], account());
        let keys: Vec<SegmentKey> = got.iter().map(|s| s.key).collect();
        assert_eq!(keys, [SegmentKey::Account, SegmentKey::FiveHour]);
    }
}
