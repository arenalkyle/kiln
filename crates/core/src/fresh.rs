//! "Continue fresh": when a new Session is suggested in place of a large one, and the first
//! message it gets. The message is built from what Kiln already knows, without a model.

use std::collections::{BTreeMap, VecDeque};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::cards::Card;
use crate::checks::CheckRun;
use crate::digest::Digest;
use crate::events::{Entry, HookKind, parse_line};
use crate::index::Index;
use crate::live::{ChangedCache, ChangedFile, PlanItem, PlanState, is_own_prompt};
use crate::session::{Binding, SessionRecord};
use crate::settings::write_atomic;
use crate::ticket::Ticket;
use crate::usage::{format_tokens, model_id};
use crate::workspace::Workspace;
use crate::{Dirs, Result, Settings, workdoc};

/// A context over this many tokens is suggested once its prompt cache has expired.
pub const EXPIRED_TOKENS: u64 = 100_000;
/// The most characters of the first message.
pub const MESSAGE_CHARS: usize = 6000;
pub const CONTINUES: &str = "This continues an earlier Session whose context grew large.";
/// The version of `fresh.json`.
const VERSION: u64 = 1;
/// The most Sessions remembered.
const KEPT: usize = 200;
const ASKED: usize = 3;

/// Why a fresh Session is suggested.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Reason {
    /// The context is over the limit.
    Size,
    /// The prompt cache has expired: the next message stores the context again.
    Expired,
}

/// What a suggestion is made from.
#[derive(Debug, Clone, Copy)]
pub struct State<'a> {
    /// The turn is over and nothing is asked of the user.
    pub idle: bool,
    pub tokens: Option<u64>,
    pub model: Option<&'a str>,
    /// Unix seconds at which the prompt cache expires.
    pub cache_expires: Option<i64>,
    /// Unix seconds.
    pub now: i64,
}

/// The reasons that hold now, the size first.
pub fn reasons(settings: &Settings, s: &State<'_>) -> Vec<Reason> {
    let Some(tokens) = s.tokens.filter(|_| s.idle) else {
        return Vec::new();
    };
    let models = &settings.fresh_suggest_models;
    let limit = s
        .model
        .and_then(|m| models.get(m).or_else(|| models.get(&model_id(Some(m))?)))
        .copied()
        .unwrap_or(settings.fresh_suggest_tokens);
    let size = (tokens > limit).then_some(Reason::Size);
    let expired = (tokens > EXPIRED_TOKENS && s.cache_expires.is_some_and(|at| at <= s.now))
        .then_some(Reason::Expired);
    size.into_iter().chain(expired).collect()
}

/// The tooltip of the suggestion.
pub fn tooltip(tokens: u64) -> String {
    format!("next message re-reads {} tokens", format_tokens(tokens))
}

/// What Kiln remembers about one Session's suggestions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Remembered {
    /// The reasons whose suggestion the user closed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub closed: Vec<Reason>,
    /// The Session that took over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continued_in: Option<String>,
}

/// `fresh.json` in local app data (docs/FORMATS.md), by Session ID.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Store {
    version: u64,
    #[serde(default)]
    sessions: BTreeMap<String, Remembered>,
}

impl Store {
    fn path(dirs: &Dirs) -> std::path::PathBuf {
        dirs.data_dir().join("fresh.json")
    }

    /// Empty when there is no file or it cannot be read.
    pub fn load(dirs: &Dirs) -> Self {
        std::fs::read(Self::path(dirs))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok())
            .filter(|s| s.version <= VERSION)
            .unwrap_or_default()
    }

    /// A file written by a newer Kiln is left as it is.
    pub fn save(&self, dirs: &Dirs) -> Result<()> {
        let path = Self::path(dirs);
        let newer = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .and_then(|v| v.get("version")?.as_u64())
            .is_some_and(|v| v > VERSION);
        if newer {
            return Ok(());
        }
        let doc = serde_json::json!({ "version": VERSION, "sessions": self.sessions });
        write_atomic(&path, doc.to_string().as_bytes())
    }

    /// The reason to show for `session`: none once it was continued, and never a closed one.
    pub fn open_reason(&self, session: &str, reasons: &[Reason]) -> Option<Reason> {
        let known = self.sessions.get(session);
        if known.is_some_and(|k| k.continued_in.is_some()) {
            return None;
        }
        reasons
            .iter()
            .find(|r| known.is_none_or(|k| !k.closed.contains(r)))
            .copied()
    }

    pub fn continued_in(&self, session: &str) -> Option<&str> {
        self.sessions.get(session)?.continued_in.as_deref()
    }

    /// Closes the suggestion for every reason that holds now.
    pub fn close(&mut self, session: &str, reasons: &[Reason]) {
        let known = self.entry(session);
        for r in reasons {
            if !known.closed.contains(r) {
                known.closed.push(*r);
            }
        }
        self.prune();
    }

    pub fn continued(&mut self, session: &str, new: &str) {
        self.entry(session).continued_in = Some(new.to_owned());
        self.prune();
    }

    fn entry(&mut self, session: &str) -> &mut Remembered {
        self.sessions.entry(session.to_owned()).or_default()
    }

    /// Session IDs sort by time, so the first are the oldest.
    fn prune(&mut self) {
        while self.sessions.len() > KEPT {
            self.sessions.pop_first();
        }
    }
}

/// A Ticket or External ticket, and where it is written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TicketFact {
    pub id: String,
    pub title: Option<String>,
    pub file: Option<String>,
    pub working_doc: Option<String>,
}

/// What the first message is built from. A part that is not known is `None` or empty.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub ticket: Option<TicketFact>,
    /// Oldest first.
    pub asked: Vec<String>,
    pub last_message: Option<String>,
    pub tasks: Vec<PlanItem>,
    pub files: Vec<ChangedFile>,
    pub check: Option<CheckRun>,
    /// `id title` of each open card.
    pub cards: Vec<String>,
    /// The old Session's event log, where the longer texts are.
    pub log: Option<String>,
}

/// The last three prompts of the user and Claude's last message, from an event log. `/clear`
/// and `/resume` start over.
pub fn read_log(text: &str) -> (Vec<String>, Option<String>) {
    let mut asked = VecDeque::new();
    let mut last = None;
    for record in text.lines().filter_map(|l| parse_line(l).ok()) {
        let Entry::Hook(h) = record.entry else {
            continue;
        };
        if h.subagent {
            continue;
        }
        match &h.kind {
            HookKind::UserPrompt { text } => {
                let text = text.trim();
                if !text.is_empty() && !is_own_prompt(text) {
                    asked.push_back(text.to_owned());
                    if asked.len() > ASKED {
                        asked.pop_front();
                    }
                }
            }
            HookKind::Stop => {
                if let Some(m) = h.raw.get("last_assistant_message").and_then(|v| v.as_str())
                    && !m.trim().is_empty()
                {
                    last = Some(m.trim().to_owned());
                }
            }
            HookKind::SessionStart { source }
                if matches!(source.as_deref(), Some("clear" | "resume")) =>
            {
                asked.clear();
                last = None;
            }
            _ => {}
        }
    }
    (asked.into(), last)
}

/// Reads the facts of `record`. Reads files and runs git, so it belongs off the UI thread.
pub fn gather(
    ws: &Workspace,
    dirs: &Dirs,
    record: &SessionRecord,
    digest: &Digest,
    cards: &[Card],
    tickets: bool,
) -> Facts {
    let log = dirs.events_dir().join(format!("{}.jsonl", record.id));
    let (asked, last_message) = read_log(&String::from_utf8_lossy(
        &std::fs::read(&log).unwrap_or_default(),
    ));
    let index = Index::open(ws, dirs).ok();
    let binding = tickets.then(|| record.binding.id()).flatten();
    let ticket = binding.map(|id| {
        let mut fact = TicketFact {
            id: id.to_owned(),
            ..TicketFact::default()
        };
        if matches!(record.binding, Binding::External { .. }) {
            fact.title = workdoc::stub_title(ws, id);
            fact.working_doc = workdoc::resolve_for_external(ws, id).map(|d| d.display(ws));
        } else if let Some(found) = index.as_ref().and_then(|i| i.resolve(id).ok())
            && let Ok(t) = Ticket::read(&found.path)
        {
            fact.title = Some(t.title.clone());
            fact.file = Some(found.path.display().to_string());
            fact.working_doc = workdoc::resolve_for_ticket(ws, &t).map(|d| d.display(ws));
        }
        fact
    });
    let files = index.map_or_else(Vec::new, |index| {
        ChangedCache::default()
            .files(&index, record, &digest.touched, Instant::now())
            .to_vec()
    });
    let cards = cards
        .iter()
        .filter(|c| {
            c.is_open()
                && (c
                    .session
                    .as_ref()
                    .is_some_and(|s| s.to_string() == record.id)
                    || (binding.is_some() && c.ticket.as_deref() == binding))
        })
        .map(|c| format!("{} {}", c.id, c.title))
        .collect();
    Facts {
        ticket,
        asked,
        last_message,
        tasks: digest.live.plan.clone(),
        files,
        check: digest.checks.first().cloned(),
        cards,
        log: Some(log.display().to_string()),
    }
}

/// `text` in at most `max` characters, a cut marked with `…`.
fn cut(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        None => text.to_owned(),
        Some(_) => {
            let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
            out.push('…');
            out
        }
    }
}

/// As many of `lines` as fit in `max` characters, then how many are left out.
fn list(lines: impl ExactSizeIterator<Item = String>, max: usize) -> String {
    let total = lines.len();
    let mut out = String::new();
    let mut used = 0;
    for (n, line) in lines.enumerate() {
        let line = format!("\n- {}", cut(&line, 160));
        used += line.chars().count();
        if used > max {
            out.push_str(&format!("\n- and {} more", total - n));
            break;
        }
        out.push_str(&line);
    }
    out
}

/// The first message of the new Session, at most [`MESSAGE_CHARS`] characters.
pub fn message(f: &Facts) -> String {
    let mut parts = vec![format!("{CONTINUES} What Kiln knows about it is below.")];
    let log = f.log.as_deref().map(|l| cut(l, 200));
    let rest = |what: &str| {
        log.as_deref()
            .map_or_else(String::new, |l| format!("\n{what}: {l}"))
    };
    if let Some(t) = &f.ticket {
        let title = t
            .title
            .as_deref()
            .map_or_else(String::new, |x| format!(": {}", cut(x, 160)));
        let mut part = format!("Ticket {}{title}", cut(&t.id, 40));
        if let Some(file) = &t.file {
            part.push_str(&format!("\nTicket file: {}", cut(file, 200)));
        }
        if let Some(doc) = &t.working_doc {
            part.push_str(&format!("\nWorking Doc: {}", cut(doc, 200)));
        }
        parts.push(part);
    }
    if !f.asked.is_empty() {
        let lines = f.asked.iter().map(|a| format!("\n- {}", cut(a, 350)));
        parts.push(format!(
            "Last asked, oldest first:{}{}",
            lines.collect::<String>(),
            rest("Full text")
        ));
    }
    let last_at = parts.len();
    let open: Vec<String> = f
        .tasks
        .iter()
        .filter(|t| t.state != PlanState::Done)
        .map(|t| match t.state {
            PlanState::InProgress => format!("(in progress) {}", t.text),
            _ => t.text.clone(),
        })
        .collect();
    if !open.is_empty() {
        parts.push(format!(
            "Open tasks:{}{}",
            list(open.into_iter(), 800),
            rest("The whole list")
        ));
    }
    if !f.files.is_empty() {
        let lines = f.files.iter().map(|x| match (x.added, x.removed) {
            (Some(a), Some(r)) => format!("{} +{a} -{r}", x.path),
            _ => format!("{} (binary)", x.path),
        });
        parts.push(format!(
            "Changed files:{}\nThe changes: git status and git diff",
            list(lines, 700)
        ));
    }
    if let Some(c) = &f.check {
        let counts = c.counts.map_or_else(String::new, |n| {
            format!(" ({} passed, {} failed)", n.passed, n.failed)
        });
        let since = match c.changed_after {
            0 => String::new(),
            n => format!(", {n} files changed since"),
        };
        parts.push(format!(
            "Latest check: {}: {}{counts}{since}{}",
            cut(&c.command, 200),
            c.outcome.as_str(),
            rest("Its output")
        ));
    }
    if !f.cards.is_empty() {
        parts.push(format!(
            "Open cards:{}\nThe cards: kiln cards list",
            list(f.cards.iter().cloned(), 450)
        ));
    }
    if let Some(m) = &f.last_message {
        let head = "Claude's last message:\n";
        let tail = rest("Full text");
        let others =
            parts.join("\n\n").chars().count() + "\n\n".len() + head.len() + tail.chars().count();
        let room = MESSAGE_CHARS.saturating_sub(others).min(1600);
        parts.insert(last_at, format!("{head}{}{tail}", cut(m, room)));
    }
    cut(&parts.join("\n\n"), MESSAGE_CHARS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(tokens: u64, expires: Option<i64>) -> State<'static> {
        State {
            idle: true,
            tokens: Some(tokens),
            model: Some("claude-opus-5-6"),
            cache_expires: expires,
            now: 1000,
        }
    }

    #[test]
    fn both_reasons_hold_on_their_own_limits() {
        let mut settings = Settings::default();
        assert!(reasons(&settings, &state(200_000, None)).is_empty());
        assert_eq!(
            reasons(&settings, &state(200_001, Some(2000))),
            [Reason::Size]
        );
        assert_eq!(
            reasons(&settings, &state(100_001, Some(1000))),
            [Reason::Expired]
        );
        assert!(reasons(&settings, &state(100_000, Some(0))).is_empty());
        assert_eq!(
            reasons(&settings, &state(240_000, Some(0))),
            [Reason::Size, Reason::Expired]
        );
        settings
            .fresh_suggest_models
            .insert("claude-opus-5-6".into(), 500_000);
        assert!(reasons(&settings, &state(240_000, None)).is_empty());
    }

    #[test]
    fn nothing_is_suggested_while_working_or_waiting() {
        let mut busy = state(900_000, Some(0));
        busy.idle = false;
        assert!(reasons(&Settings::default(), &busy).is_empty());
        assert_eq!(tooltip(240_000), "next message re-reads 240k tokens");
    }

    #[test]
    fn closing_is_remembered_by_reason_and_continuing_ends_it() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = Dirs::new(dir.path().join("config"), dir.path().join("data"));
        let both = [Reason::Size, Reason::Expired];
        let mut store = Store::load(&dirs);
        store.close("s1", &[Reason::Size]);
        store.save(&dirs).unwrap();
        let mut store = Store::load(&dirs);
        assert_eq!(store.open_reason("s1", &both), Some(Reason::Expired));
        assert_eq!(store.open_reason("s1", &[Reason::Size]), None);
        store.continued("s1", "s2");
        assert_eq!(store.open_reason("s1", &both), None);
        assert_eq!(store.continued_in("s1"), Some("s2"));

        std::fs::write(Store::path(&dirs), r#"{"version":9}"#).unwrap();
        store.save(&dirs).unwrap();
        assert_eq!(
            std::fs::read_to_string(Store::path(&dirs)).unwrap(),
            r#"{"version":9}"#
        );
    }

    #[test]
    fn an_empty_session_has_only_the_opening_line() {
        let text = message(&Facts::default());
        assert!(
            text.starts_with("This continues") && !text.contains('\n'),
            "{text}"
        );
    }

    fn full(times: usize) -> Facts {
        let long = |s: &str| s.repeat(times);
        Facts {
            ticket: Some(TicketFact {
                id: "KLN-1".into(),
                title: Some(long("A title ")),
                file: Some("tickets/KLN-1.md".into()),
                working_doc: Some("tickets/KLN-1/doc.md".into()),
            }),
            asked: vec![long("first "), long("second "), long("third ")],
            last_message: Some(long("Done with the parser. ")),
            tasks: (0..times)
                .map(|i| PlanItem {
                    text: format!("task {i} {}", long("x")),
                    state: PlanState::Pending,
                })
                .collect(),
            files: (0..times)
                .map(|i| ChangedFile {
                    path: format!("src/{i}.rs"),
                    added: Some(3),
                    removed: Some(1),
                    others: Vec::new(),
                })
                .collect(),
            check: Some(CheckRun {
                started: time::OffsetDateTime::UNIX_EPOCH,
                ended: None,
                duration: None,
                command: long("cargo test "),
                kind: crate::checks::CheckKind::Test,
                scope: String::new(),
                outcome: crate::checks::Outcome::Fail,
                counts: None,
                changed_after: 0,
                subagent: false,
            }),
            cards: (0..times)
                .map(|i| format!("{i} {}", long("card ")))
                .collect(),
            log: Some("events/s1.jsonl".into()),
        }
    }

    #[test]
    fn a_full_session_names_every_part_and_where_the_rest_is() {
        let text = message(&full(1));
        for part in [
            "Ticket KLN-1: A title",
            "Working Doc: tickets/KLN-1/doc.md",
            "Last asked",
            "- third",
            "Claude's last message",
            "Open tasks:\n- task 0",
            "src/0.rs +3 -1",
            "Latest check: cargo test : fail",
            "Open cards:",
            "git diff",
            "kiln cards list",
            "events/s1.jsonl",
        ] {
            assert!(text.contains(part), "{part} in {text}");
        }
    }

    #[test]
    fn a_huge_session_stays_under_the_limit_and_keeps_every_part() {
        let text = message(&full(2000));
        assert!(text.chars().count() <= MESSAGE_CHARS);
        for part in [
            "Open tasks:",
            "Changed files:",
            "Latest check:",
            "Open cards:",
            "more",
        ] {
            assert!(text.contains(part), "{part} in {text}");
        }
    }

    #[test]
    fn the_log_gives_the_last_three_prompts_and_the_last_message() {
        let line = |payload: &str| {
            format!(r#"{{"v":1,"ts":"2026-01-01T00:00:00Z","session":"s1","payload":{payload}}}"#)
        };
        let prompt = |t: &str| {
            line(&format!(
                r#"{{"hook_event_name":"UserPromptSubmit","prompt":"{t}"}}"#
            ))
        };
        let stop = line(r#"{"hook_event_name":"Stop","last_assistant_message":"All done."}"#);
        let log = [
            prompt("one"),
            prompt("two"),
            prompt("<task-notification>x</task-notification>"),
            prompt("three"),
            stop,
            prompt("four"),
        ]
        .join("\n");
        let (asked, last) = read_log(&log);
        assert_eq!(asked, ["two", "three", "four"]);
        assert_eq!(last.as_deref(), Some("All done."));
    }

    #[test]
    fn a_model_limit_without_the_suffix_covers_the_long_context_model() {
        let mut settings = Settings::default();
        settings
            .fresh_suggest_models
            .insert("claude-opus-5-6".into(), 500_000);
        let long = State {
            model: Some("claude-opus-5-6[1m]"),
            ..state(240_000, None)
        };
        assert_eq!(reasons(&settings, &long), []);
        settings
            .fresh_suggest_models
            .insert("claude-opus-5-6".into(), 100);
        settings
            .fresh_suggest_models
            .insert("claude-opus-5-6[1m]".into(), 500_000);
        assert_eq!(reasons(&settings, &long), []);
    }

    #[test]
    fn the_message_at_its_fullest_keeps_the_cards() {
        let long = |n: usize| "x".repeat(n);
        let facts = Facts {
            ticket: Some(TicketFact {
                id: "KLN-1".into(),
                title: Some(long(300)),
                file: Some(long(300)),
                working_doc: Some(long(300)),
            }),
            asked: vec![long(400), long(400), long(400)],
            last_message: Some(long(2000)),
            tasks: (0..10)
                .map(|_| PlanItem {
                    text: long(200),
                    state: PlanState::Pending,
                })
                .collect(),
            files: (0..30)
                .map(|i| ChangedFile {
                    path: format!("src/{}/{i}.rs", long(120)),
                    added: Some(3),
                    removed: Some(1),
                    others: Vec::new(),
                })
                .collect(),
            check: Some(CheckRun {
                command: long(300),
                ..full(1).check.unwrap()
            }),
            cards: (0..10).map(|_| long(200)).collect(),
            log: Some(long(300)),
        };
        let text = message(&facts);
        assert!(text.chars().count() <= 6000, "{}", text.chars().count());
        assert!(text.ends_with("The cards: kiln cards list"), "{text}");
    }
}
