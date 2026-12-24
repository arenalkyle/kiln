//! How warnings are shown (see [`kiln_core::warnings`]): which are still unseen, what is pinned
//! in the activity feed and what the diff sidebar says about a shared file. Seen is kept in
//! memory only, and nothing here blocks or acts.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::time::Duration;

use kiln_core::activity::{ActivityEntry, ActivityKind};
use kiln_core::digest::Digest;
use kiln_core::time::OffsetDateTime;
use kiln_core::warnings::{Warning, WarningKind};

/// After a restart, only warnings this recent start unseen.
const UNSEEN_AT_START: Duration = Duration::from_secs(3600);
/// Warnings pinned in the activity feed; the rest are counted.
pub const PINNED: usize = 3;

#[derive(Debug)]
pub struct Seen {
    since: OffsetDateTime,
    ids: HashSet<String>,
}

impl Seen {
    pub fn new(started: OffsetDateTime) -> Self {
        Self {
            since: started - UNSEEN_AT_START,
            ids: HashSet::new(),
        }
    }

    pub fn unseen(&self, warning: &Warning) -> bool {
        warning.ts >= self.since && !self.ids.contains(&warning.id)
    }

    pub fn mark(&mut self, id: &str) {
        self.ids.insert(id.to_owned());
    }

    /// Marks the row `id` of `rows`, and with it the warning it restates.
    pub fn mark_row<'a>(&mut self, id: &str, rows: impl IntoIterator<Item = &'a Warning>) {
        if let Some(base) = rows.into_iter().find(|w| w.id == id).and_then(restated) {
            self.mark(base);
        }
        self.mark(id);
    }
}

/// The destructive warning a same-checkout warning about this Session's own command restates.
pub fn restated(warning: &Warning) -> Option<&str> {
    match &warning.kind {
        WarningKind::SameCheckout {
            other,
            by_other: false,
        } => warning.id.strip_suffix(other.as_str())?.strip_suffix(':'),
        _ => None,
    }
}

/// One row per command: a destructive warning goes when a same-checkout one says it too.
pub fn merged(warnings: Vec<&Warning>) -> Vec<&Warning> {
    let restated: HashSet<&str> = warnings.iter().filter_map(|w| restated(w)).collect();
    warnings
        .into_iter()
        .filter(|w| !restated.contains(w.id.as_str()))
        .collect()
}

/// Of the unseen warnings, newest first, those pinned and how many more there are.
pub fn pinned<T>(mut unseen: Vec<T>) -> (Vec<T>, usize) {
    let more = unseen.len().saturating_sub(PINNED);
    unseen.truncate(PINNED);
    (unseen, more)
}

/// "2 unseen warnings".
pub fn count_tip(n: usize) -> String {
    match n {
        1 => "1 unseen warning".to_owned(),
        n => format!("{n} unseen warnings"),
    }
}

/// The step of the activity list is one a warning is about.
///
/// At `&& (w.ts == entry.ts`: Repeats of one command share an entry.
pub fn marks(entry: &ActivityEntry, warnings: &[Warning]) -> bool {
    entry.kind == ActivityKind::Command
        && warnings.iter().any(|w| {
            matches!(
                w.kind,
                WarningKind::Destructive(_)
                    | WarningKind::SameCheckout {
                        by_other: false,
                        ..
                    }
            ) && w.subagent == entry.subagent
                && (w.ts == entry.ts
                    || (entry.count > 1 && entry.ts <= w.ts && w.ts <= entry.last_ts))
        })
}

/// Each file more than one live Session edited, with those Sessions.
pub fn shared_files(digests: &HashMap<String, Digest>) -> Vec<(String, Vec<String>)> {
    let mut files: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (session, digest) in digests {
        for file in digest.touched.iter().filter(|f| !f.others.is_empty()) {
            let editors = files.entry(&file.path).or_default();
            editors.insert(session);
            editors.extend(file.others.iter().map(String::as_str));
        }
    }
    files
        .into_iter()
        .map(|(path, ids)| {
            (
                path.to_owned(),
                ids.into_iter().map(str::to_owned).collect(),
            )
        })
        .collect()
}

/// "also Session 2": the editors of a file other than the Session in front. `name` turns a
/// Session ID into what follows "Session ".
pub fn also(
    editors: &[String],
    focused: Option<&str>,
    name: impl Fn(&str) -> String,
) -> Option<String> {
    let mut others: Vec<String> = editors
        .iter()
        .filter(|id| Some(id.as_str()) != focused)
        .map(|id| name(id))
        .collect();
    others.sort();
    others.dedup();
    (!others.is_empty()).then(|| format!("also Session {}", others.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kiln_core::warnings::Touched;
    use kiln_core::warnings::{Destructive, WarningState};

    fn warning(id: &str, ts: OffsetDateTime) -> Warning {
        Warning {
            id: id.into(),
            ts,
            session: "s".into(),
            subagent: false,
            kind: WarningKind::Destructive(Destructive::Git),
            command: "git reset --hard".into(),
            state: WarningState::Ran,
        }
    }

    #[test]
    fn pinned_keeps_three_in_order_and_counts_the_rest() {
        assert_eq!(pinned(vec![5, 4, 3, 2, 1]), (vec![5, 4, 3], 2));
        assert_eq!(pinned(vec![1]), (vec![1], 0));
    }

    #[test]
    fn seen_and_older_than_an_hour_before_the_start_are_not_unseen() {
        let start = OffsetDateTime::UNIX_EPOCH + Duration::from_secs(10_000);
        let mut seen = Seen::new(start);
        let recent = warning("a", start - Duration::from_secs(3599));
        assert!(seen.unseen(&recent));
        assert!(!seen.unseen(&warning("b", start - Duration::from_secs(3601))));
        seen.mark("a");
        assert!(!seen.unseen(&recent));
    }

    #[test]
    fn one_command_in_a_shared_checkout_is_one_row_and_stays_seen() {
        let ts = OffsetDateTime::UNIX_EPOCH;
        let own = warning("s:1:0", ts);
        let mut shared = warning("s:1:0:other", ts);
        shared.kind = WarningKind::SameCheckout {
            other: "other".into(),
            by_other: false,
        };
        let rows = merged(vec![&shared, &own]);
        assert_eq!(rows, vec![&shared]);

        let mut seen = Seen::new(ts);
        seen.mark_row(&shared.id, rows);
        assert!(!seen.unseen(&shared));
        assert!(!seen.unseen(&own));
    }

    #[test]
    fn the_step_of_a_warning_is_marked() {
        let ts = OffsetDateTime::UNIX_EPOCH;
        let mut entry = ActivityEntry {
            ts,
            last_ts: ts,
            kind: ActivityKind::Command,
            path: None,
            detail: Some("git reset --hard".into()),
            tool: "Bash".into(),
            subagent: false,
            count: 1,
        };
        let warnings = [warning("a", ts)];
        assert!(marks(&entry, &warnings));
        entry.ts = ts + Duration::from_secs(1);
        assert!(!marks(&entry, &warnings));
    }

    #[test]
    fn the_sidebar_names_the_other_sessions() {
        let digest = |others: &[&str]| Digest {
            touched: vec![Touched {
                path: "/r/a.rs".into(),
                others: others.iter().map(|s| (*s).to_owned()).collect(),
            }],
            ..Digest::default()
        };
        let digests = HashMap::from([
            ("one".to_owned(), digest(&["two"])),
            ("two".to_owned(), digest(&["one"])),
        ]);
        let shared = shared_files(&digests);
        assert_eq!(shared.len(), 1);
        let name = |id: &str| if id == "one" { "1" } else { "2" }.to_owned();
        let editors = &shared[0].1;
        assert_eq!(
            also(editors, Some("one"), name).as_deref(),
            Some("also Session 2")
        );
        assert_eq!(
            also(editors, Some("two"), name).as_deref(),
            Some("also Session 1")
        );
        assert_eq!(
            also(editors, None, name).as_deref(),
            Some("also Session 1, 2")
        );
        assert_eq!(also(&[], None, name), None);
        assert_eq!(count_tip(1), "1 unseen warning");
        assert_eq!(count_tip(2), "2 unseen warnings");
    }
}
