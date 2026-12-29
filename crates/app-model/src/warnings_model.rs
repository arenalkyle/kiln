//! How warnings are shown (see [`kiln_core::warnings`]): which rows say one command twice and
//! what the diff sidebar says about a shared file. What is unseen is the inbox
//! ([`kiln_core::inbox`]). Nothing here blocks or acts.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use kiln_core::activity::{ActivityEntry, ActivityKind};
use kiln_core::digest::Digest;
use kiln_core::warnings::{Warning, WarningKind};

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
    use kiln_core::time::OffsetDateTime;
    use kiln_core::warnings::Touched;
    use kiln_core::warnings::{Destructive, WarningState};
    use std::time::Duration;

    fn warning(id: &str, ts: OffsetDateTime) -> Warning {
        Warning {
            id: id.into(),
            ts,
            session: "s".into(),
            subagent: false,
            kind: WarningKind::Destructive(Destructive::Git),
            command: "git reset --hard".into(),
            words: Vec::new(),
            state: WarningState::Ran,
        }
    }

    #[test]
    fn one_command_in_a_shared_checkout_is_one_row() {
        let ts = OffsetDateTime::UNIX_EPOCH;
        let own = warning("s:1:0", ts);
        let mut shared = warning("s:1:0:other", ts);
        shared.kind = WarningKind::SameCheckout {
            other: "other".into(),
            by_other: false,
        };
        assert_eq!(merged(vec![&shared, &own]), vec![&shared]);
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
