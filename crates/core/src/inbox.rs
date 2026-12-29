//! The inbox: the warnings, errors and usage limits the user has not seen. Kept in local app
//! data (`docs/FORMATS.md`, "Inbox file") so that they survive a restart.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;

use crate::Result;
use crate::patterns::HiddenWarnings;
use crate::settings::write_atomic;

/// The version of the file this build writes.
const VERSION: u32 = 1;
/// A warning from longer ago than this before the start is not taken in.
const TAKEN_AT_START: Duration = Duration::from_secs(3600);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    Warning,
    Error,
    Limit,
}

/// One unseen thing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// A warning's own ID, else one made here.
    pub id: String,
    pub kind: EntryKind,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The destructive warning a same-checkout warning restates: seen with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// The words a pattern matches ([`crate::patterns`]); a same-file warning has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<String>,
    /// Unix time in seconds.
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Seen {
    id: String,
    at: i64,
}

#[derive(Serialize)]
struct File {
    v: u32,
    entries: Vec<Entry>,
    /// Warnings marked seen: they are derived from the event logs again after a restart.
    seen: Vec<Seen>,
}

/// The items of the list `key`. One this build cannot read is left out, not the whole file.
fn list<T: DeserializeOwned>(file: Option<&Value>, key: &str) -> Vec<T> {
    file.and_then(|f| f.get(key)?.as_array())
        .into_iter()
        .flatten()
        .filter_map(|item| serde_json::from_value(item.clone()).ok())
        .collect()
}

#[derive(Debug)]
pub struct Inbox {
    path: PathBuf,
    /// Oldest first.
    entries: Vec<Entry>,
    seen: Vec<Seen>,
    /// Unix time: warnings from before it are not new.
    since: i64,
    /// The file is from a newer Kiln: it is left as it is.
    newer: bool,
}

impl Inbox {
    /// Reads `path`. A missing or unreadable file is an empty inbox.
    pub fn load(path: PathBuf, started: OffsetDateTime) -> Self {
        let since = (started - TAKEN_AT_START).unix_timestamp();
        let value: Option<Value> = fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok());
        let newer = value
            .as_ref()
            .and_then(|v| v.get("v")?.as_u64())
            .is_some_and(|v| v > u64::from(VERSION));
        let kept = value.as_ref().filter(|_| !newer);
        let entries = list(kept, "entries");
        let mut seen: Vec<Seen> = list(kept, "seen");
        // Older ones are never taken in again, so they need no memory.
        seen.retain(|s| s.at >= since);
        Self {
            path,
            entries,
            seen,
            since,
            newer,
        }
    }

    pub fn save(&self) -> Result<()> {
        if self.newer {
            return Ok(());
        }
        let file = File {
            v: VERSION,
            entries: self.entries.clone(),
            seen: self.seen.clone(),
        };
        let bytes = serde_json::to_vec(&file).unwrap_or_default();
        write_atomic(&self.path, &bytes)
    }

    /// The unseen entries, oldest first.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn contains(&self, id: &str) -> bool {
        self.entries.iter().any(|e| e.id == id)
    }

    /// Takes in a warning; true when it is new, so that it may pop up.
    pub fn add_warning(&mut self, entry: Entry) -> bool {
        let known = entry.at < self.since
            || self.seen.iter().any(|s| s.id == entry.id)
            || self
                .entries
                .iter()
                .any(|e| e.id == entry.id || e.base.as_deref() == Some(&entry.id));
        if known {
            return false;
        }
        if let Some(base) = &entry.base {
            self.entries.retain(|e| &e.id != base);
        }
        self.entries.push(entry);
        true
    }

    /// Says a kept warning anew, as when the command it was asked about has run since. True when
    /// that changed it.
    pub fn reword(&mut self, id: &str, text: &str) -> bool {
        let entry = self
            .entries
            .iter_mut()
            .find(|e| e.id == id && e.text != text);
        entry.map(|e| text.clone_into(&mut e.text)).is_some()
    }

    /// Takes in an error or a limit and returns its ID. The same text while still unseen keeps
    /// one entry, with the newest time.
    pub fn add_message(&mut self, kind: EntryKind, text: &str, now: OffsetDateTime) -> String {
        let same = self
            .entries
            .iter()
            .position(|e| e.kind == kind && e.text == text);
        let entry = match same {
            Some(at) => {
                let mut entry = self.entries.remove(at);
                entry.at = now.unix_timestamp();
                entry
            }
            None => Entry {
                id: format!("message:{}", now.unix_timestamp_nanos()),
                kind,
                text: text.to_owned(),
                session: None,
                base: None,
                words: Vec::new(),
                at: now.unix_timestamp(),
            },
        };
        let id = entry.id.clone();
        self.entries.push(entry);
        id
    }

    /// Marks one entry seen, and with it the warning it restates. Returns the IDs that are now
    /// seen.
    pub fn see(&mut self, id: &str) -> Vec<String> {
        let Some(at) = self.entries.iter().position(|e| e.id == id) else {
            return Vec::new();
        };
        let entry = self.entries.remove(at);
        let mut ids = vec![entry.id.clone()];
        if entry.kind == EntryKind::Warning {
            ids.extend(entry.base);
            for id in &ids {
                self.entries.retain(|e| &e.id != id);
                self.seen.push(Seen {
                    id: id.clone(),
                    at: entry.at,
                });
            }
        }
        ids
    }

    /// A seen warning met again: it is remembered from its newest time, so that a restart does
    /// not take it for a new one. True when that moved.
    pub fn met(&mut self, id: &str, at: i64) -> bool {
        let mut moved = false;
        for seen in self.seen.iter_mut().filter(|s| s.id == id && s.at < at) {
            seen.at = at;
            moved = true;
        }
        moved
    }

    /// Remembers a hidden warning as seen, so that it is not new once it is shown again. True
    /// when that changed anything.
    pub fn silence(&mut self, id: &str, at: i64) -> bool {
        if at < self.since {
            return false;
        }
        if self.seen.iter().any(|s| s.id == id) {
            return self.met(id, at);
        }
        self.entries.retain(|e| e.id != id);
        self.seen.push(Seen { id: id.into(), at });
        true
    }

    /// Takes the unseen warnings `hidden` covers out, as seen, and returns their IDs.
    pub fn hide(&mut self, hidden: &HiddenWarnings) -> Vec<String> {
        let covered: Vec<String> = self
            .entries
            .iter()
            .filter(|e| e.kind == EntryKind::Warning && hidden.hides(&e.words))
            .map(|e| e.id.clone())
            .collect();
        covered.iter().flat_map(|id| self.see(id)).collect()
    }

    pub fn see_all(&mut self) {
        while let Some(id) = self.entries.last().map(|e| e.id.clone()) {
            self.see(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start() -> OffsetDateTime {
        OffsetDateTime::UNIX_EPOCH + Duration::from_secs(10_000)
    }

    fn warning(id: &str, at: i64) -> Entry {
        Entry {
            id: id.into(),
            kind: EntryKind::Warning,
            text: format!("warning {id}"),
            session: Some("s".into()),
            base: None,
            words: Vec::new(),
            at,
        }
    }

    fn inbox(dir: &tempfile::TempDir) -> Inbox {
        Inbox::load(dir.path().join("inbox.json"), start())
    }

    #[test]
    fn unseen_and_seen_survive_a_restart_without_being_new_again() {
        let dir = tempfile::tempdir().unwrap();
        let mut before = inbox(&dir);
        assert!(before.add_warning(warning("a", 9000)));
        assert!(before.add_warning(warning("b", 9000)));
        before.see("b");
        before.save().unwrap();

        let mut after = inbox(&dir);
        assert_eq!(after.entries().len(), 1);
        assert!(!after.add_warning(warning("a", 9000)));
        assert!(!after.add_warning(warning("b", 9000)));
    }

    #[test]
    fn a_kept_warning_is_reworded_without_being_new_again() {
        let dir = tempfile::tempdir().unwrap();
        let mut inbox = inbox(&dir);
        assert!(inbox.add_warning(warning("a", 9000)));
        assert!(inbox.reword("a", "ran it"));
        assert!(!inbox.reword("a", "ran it"));
        assert!(!inbox.reword("b", "ran it"));
        assert_eq!(inbox.entries()[0].text, "ran it");
    }

    #[test]
    fn a_warning_from_more_than_an_hour_before_the_start_is_not_taken_in() {
        let dir = tempfile::tempdir().unwrap();
        let mut inbox = inbox(&dir);
        assert!(!inbox.add_warning(warning("old", 10_000 - 3601)));
        assert!(inbox.add_warning(warning("new", 10_000 - 3599)));
    }

    #[test]
    fn the_same_error_keeps_one_entry_with_the_newest_time() {
        let dir = tempfile::tempdir().unwrap();
        let mut inbox = inbox(&dir);
        let one = inbox.add_message(EntryKind::Error, "Could not save", start());
        let later = start() + Duration::from_secs(60);
        let two = inbox.add_message(EntryKind::Error, "Could not save", later);
        assert_eq!(one, two);
        assert_eq!(inbox.entries().len(), 1);
        assert_eq!(inbox.entries()[0].at, later.unix_timestamp());
        inbox.see(&one);
        inbox.add_message(EntryKind::Error, "Could not save", later);
        assert_eq!(inbox.entries().len(), 1);
    }

    #[test]
    fn a_restating_warning_replaces_the_one_it_restates_and_both_are_seen() {
        let dir = tempfile::tempdir().unwrap();
        let mut inbox = inbox(&dir);
        assert!(inbox.add_warning(warning("s:1:0", 9000)));
        let shared = Entry {
            base: Some("s:1:0".into()),
            ..warning("s:1:0:other", 9000)
        };
        assert!(inbox.add_warning(shared));
        assert_eq!(inbox.entries().len(), 1);
        assert!(!inbox.add_warning(warning("s:1:0", 9000)));
        inbox.see("s:1:0:other");
        assert!(inbox.entries().is_empty());
        assert!(!inbox.add_warning(warning("s:1:0", 9000)));
    }

    #[test]
    fn a_hidden_warning_is_not_new_again_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let mut before = inbox(&dir);
        let command = |id: &str, word: &str| Entry {
            words: ["git", word, "."].map(String::from).to_vec(),
            ..warning(id, 9000)
        };
        before.add_warning(command("a", "checkout"));
        before.add_warning(command("b", "restore"));
        let hidden = HiddenWarnings {
            patterns: vec!["git checkout *".into()],
            ..HiddenWarnings::default()
        };
        assert_eq!(before.hide(&hidden), ["a"]);
        assert!(before.silence("c", 9000));
        assert!(!before.silence("c", 9000));
        before.save().unwrap();

        let mut after = inbox(&dir);
        assert_eq!(after.entries().len(), 1);
        for id in ["a", "b", "c"] {
            assert!(!after.add_warning(warning(id, 9000)), "{id}");
        }
        assert_eq!(after.entries()[0].words, ["git", "restore", "."]);
    }

    #[test]
    fn a_seen_or_hidden_warning_met_again_is_kept_from_its_newest_time() {
        let dir = tempfile::tempdir().unwrap();
        let mut before = inbox(&dir);
        before.add_warning(warning("seen", 10_000));
        before.see("seen");
        assert!(before.silence("hidden", 10_000));
        assert!(before.met("seen", 17_000));
        assert!(!before.met("seen", 17_000));
        assert!(before.silence("hidden", 17_000));
        before.save().unwrap();

        let later = OffsetDateTime::UNIX_EPOCH + Duration::from_secs(18_000);
        let mut after = Inbox::load(dir.path().join("inbox.json"), later);
        for id in ["seen", "hidden"] {
            assert!(!after.add_warning(warning(id, 17_000)), "{id}");
        }
    }

    #[test]
    fn an_item_of_an_unknown_kind_is_left_out_and_the_rest_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("inbox.json");
        fs::write(
            &path,
            r#"{"v":1,"entries":[
                {"id":"x","kind":"later","text":"t","session":null,"base":null,"at":9000},
                {"id":"a","kind":"warning","text":"t","session":null,"base":null,"at":9000}],
              "seen":[{"id":1},{"id":"b","at":9000}]}"#,
        )
        .unwrap();
        let mut read = inbox(&dir);
        assert_eq!(read.entries().len(), 1);
        assert!(read.contains("a"));
        assert!(!read.add_warning(warning("b", 9000)));
    }

    #[test]
    fn mark_all_seen_empties_it_and_a_newer_file_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let mut first = inbox(&dir);
        first.add_warning(warning("a", 9000));
        first.add_message(EntryKind::Limit, "5-hour limit", start());
        first.see_all();
        assert!(first.entries().is_empty());

        let path = dir.path().join("inbox.json");
        fs::write(&path, r#"{"v":2,"entries":[]}"#).unwrap();
        let newer = inbox(&dir);
        newer.save().unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            r#"{"v":2,"entries":[]}"#
        );
    }
}
