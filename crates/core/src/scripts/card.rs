//! Script Decision cards (11.2, ADR-0009): raising one for a candidate when a Session ends, and
//! saving the command to the Workspace once the user approves it. An agent may also propose one
//! from a draft file ([`crate::proposals`]); its card stores the file's path and SHA-256.
//!
//! The command text is untrusted (it comes from agent logs) and may hold secrets:
//! - a card stores no command text, only references into the event log and a SHA-256 digest of
//!   the text. [`steps_of`] reads it back to show it, and [`save`] reads it again; both refuse
//!   text that does not match the digest, so what is saved is exactly what was shown;
//! - candidates that look secret, hold invisible or control characters (the screen would not
//!   show what is saved) or are too long to review get no card;
//! - nothing is executed, file names come from a strict character set, and no existing file is
//!   overwritten.

use std::collections::BTreeSet;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use time::{Duration, OffsetDateTime};

use super::{
    Candidate, CandidateKind, Occurrence, SessionSteps, StepRef, Thresholds, call_at, detect, flat,
    is_trivial_part, looks_secret, parts, program,
};
use crate::cards::{Card, CardKind, CardOption, CardStore};
use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::events::{format_ts, read_from};
use crate::index::Index;
use crate::retro::normal_form;
use crate::session::{SessionId, SessionState, workspace_key_of};
use crate::workspace::Workspace;

/// `meta.type` of Script cards.
pub const META_TYPE: &str = "script";
/// The option that writes the Script.
pub const SAVE: &str = "save";
/// The option that only records the call.
pub const DISMISS: &str = "dismiss";
/// Open Script cards of a Workspace at most.
pub const MAX_OPEN: usize = 3;
/// `meta.kind` of a Script an agent proposed.
const PROPOSED: &str = "proposed";
/// Command text longer than this is not offered: nobody reviews it.
pub const MAX_BYTES: usize = 8 * 1024;
/// Sessions looked at, newest first.
const LOOK_BACK: usize = 20;
/// Only Sessions that ended this recently raise cards (rebuilding the index raises no old ones).
const RAISE_WINDOW: Duration = Duration::hours(24);

/// One call of a Script, in full.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub tool: String,
    pub text: String,
}

pub fn is_script(card: &Card) -> bool {
    card.meta.get("type").and_then(Value::as_str) == Some(META_TYPE)
}

/// False for control characters (other than newline and tab) and for characters that are
/// invisible or reorder text, such as bidirectional overrides.
pub(crate) fn visible(c: char) -> bool {
    !(c.is_control() && !matches!(c, '\n' | '\t'))
        && !matches!(
            c,
            '\u{ad}'
                | '\u{34f}'
                | '\u{61c}'
                | '\u{115f}'
                | '\u{1160}'
                | '\u{17b4}'
                | '\u{17b5}'
                | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{e0000}'..='\u{e0fff}'
        )
}

/// Text that can be shown whole and honestly, and holds nothing that looks like a credential.
fn reviewable(steps: &[Step]) -> bool {
    !steps.is_empty()
        && steps.iter().map(|s| s.text.len()).sum::<usize>() <= MAX_BYTES
        && steps
            .iter()
            .all(|s| s.text.chars().all(visible) && !looks_secret(&s.text))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Identifies the exact text of the steps.
fn digest(steps: &[Step]) -> String {
    let mut h = Sha256::new();
    for s in steps {
        for field in [&s.tool, &s.text] {
            h.update((field.len() as u64).to_le_bytes());
            h.update(field.as_bytes());
        }
    }
    hex(&h.finalize())
}

/// Identifies a step however it was spaced, so a dismissed one is known again.
fn step_hash(s: &Step) -> String {
    let mut h = Sha256::new();
    h.update(s.tool.as_bytes());
    h.update([0]);
    h.update(flat(&s.text).as_bytes());
    hex(&h.finalize()[..8])
}

/// Reads the calls `refs` of one Session's log.
fn read_steps(dirs: &Dirs, session: &SessionId, records: &[usize]) -> Result<Vec<Step>> {
    let log = dirs.events_dir().join(format!("{session}.jsonl"));
    let all = read_from(&log, 0)?.records;
    records
        .iter()
        .map(|&record| {
            let at = StepRef {
                session: session.to_string(),
                record,
            };
            call_at(&all, &at)
                .map(|(tool, text)| Step { tool, text })
                .ok_or_else(|| changed("the event log no longer has the command"))
        })
        .collect()
}

fn changed(why: &str) -> Error {
    Error::Card(format!("{why}; nothing was saved"))
}

fn meta_text<'a>(card: &'a Card, key: &str) -> Result<&'a str> {
    card.meta
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Card(format!("the Script card lacks `{key}`")))
}

/// The full text of a Script card's steps, to show it. Fails unless it is exactly the text the
/// card was raised for.
pub fn steps_of(dirs: &Dirs, card: &Card) -> Result<Vec<Step>> {
    if card.meta["draft"].is_string() {
        let text = crate::proposals::draft_of(card)?;
        return Ok(vec![Step {
            tool: meta_text(card, "tool")?.to_owned(),
            text: text.trim_end().to_owned(),
        }]);
    }
    let session = SessionId::parse(meta_text(card, "session")?)?;
    let records: Vec<usize> = card
        .meta
        .get("records")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_u64().and_then(|n| usize::try_from(n).ok()))
                .collect()
        })
        .unwrap_or_default();
    let steps = read_steps(dirs, &session, &records)?;
    if digest(&steps) != meta_text(card, "digest")? || !reviewable(&steps) {
        return Err(changed(
            "the command is not the one this card was raised for",
        ));
    }
    Ok(steps)
}

/// A file name part: `a-z`, `0-9` and `-` only.
fn slugify(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.truncate(40);
    out.trim_end_matches('-').to_owned()
}

/// A short name from the program (and subcommand) of the first working command, or for a lookup
/// from the last file it read. Never the command itself.
fn script_name(kind: CandidateKind, steps: &[Step]) -> String {
    let base = |path: &str| {
        let name = path.rsplit(['/', '\\']).next().unwrap_or("");
        name.strip_suffix(".exe").unwrap_or(name).to_owned()
    };
    let name = if kind == CandidateKind::Lookup {
        let read = steps.iter().rev().find(|s| s.tool == "Read");
        match read {
            Some(s) => format!("find {}", base(&s.text)),
            None => "lookup".to_owned(),
        }
    } else {
        steps.first().map_or_else(String::new, |s| {
            let all = parts(&s.text);
            let part = all.iter().find(|p| !is_trivial_part(p)).or(all.first());
            let (prog, arg) = part.map_or(("", ""), |p| program(p));
            let word = arg.len() <= 20
                && arg.starts_with(|c: char| c.is_ascii_alphabetic())
                && arg
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
            let arg = if word { arg } else { "" };
            format!("{} {arg}", base(prog))
        })
    };
    file_name(&name)
}

/// `name` as the stem of a Script file.
fn file_name(name: &str) -> String {
    let slug = slugify(name);
    let device = matches!(slug.as_str(), "con" | "prn" | "aux" | "nul")
        || (slug.len() == 4
            && (slug.starts_with("com") || slug.starts_with("lpt"))
            && slug.ends_with(|c: char| c.is_ascii_digit()));
    match slug.as_str() {
        "" => "script".to_owned(),
        "skill" | "readme" => format!("{slug}-script"),
        _ if device => format!("{slug}-script"),
        _ => slug,
    }
}

fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

fn card_for(c: &Candidate, steps: &[Step], at: &[StepRef], workspace: &str) -> Card {
    let name = script_name(c.kind, steps);
    let mut card = Card::new(
        CardKind::Decision,
        format!("Save as a Script: {name}"),
        workspace,
    );
    let what = match c.kind {
        CandidateKind::Repeated => "A command path that Sessions repeated",
        CandidateKind::Long => "A long command",
        CandidateKind::Lookup => "A chain of searches and reads",
    };
    card.body_md = format!(
        "{what}: {}, seen {} in {}. Saving writes the text below to `scripts/` in the \
         Workspace; nothing is run.",
        count(steps.len(), "step"),
        count(c.occurrences.len(), "time"),
        count(c.sessions().len(), "Session"),
    );
    card.options = vec![
        CardOption {
            key: SAVE.into(),
            label: "Save Script".into(),
            ..Default::default()
        },
        CardOption {
            key: DISMISS.into(),
            label: "Dismiss".into(),
            ..Default::default()
        },
    ];
    card.meta = json!({
        "type": META_TYPE,
        "key": c.key,
        "kind": c.kind.as_str(),
        "name": name,
        "session": at.first().map(|r| r.session.as_str()),
        "records": at.iter().map(|r| r.record).collect::<Vec<_>>(),
        "digest": digest(steps),
        "steps": steps.iter().map(step_hash).collect::<Vec<_>>(),
    });
    card
}

/// The card (and its "same proposal" key) for a Script an agent drafted at `path`.
pub(crate) fn proposed_card(
    path: &Path,
    shown: &str,
    draft: &crate::proposals::DraftText,
    workspace: String,
) -> std::result::Result<(String, Card), Vec<String>> {
    let extension = |x: &str| path.extension().is_some_and(|e| e.eq_ignore_ascii_case(x));
    let step = Step {
        tool: if extension("ps1") {
            "PowerShell"
        } else {
            "Bash"
        }
        .into(),
        text: draft.text.trim_end().to_owned(),
    };
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned());
    let name = file_name(&stem.unwrap_or_default());
    let hash = step_hash(&step);
    let key = format!("proposed-{hash}");
    let mut card = Card::new(
        CardKind::Decision,
        format!("Save as a Script: {name}"),
        workspace,
    );
    card.label = Some(crate::cards::Label::Script);
    card.body_md = "A Script an agent proposes. Saving writes the text below to `scripts/` in \
                    the Workspace; nothing is run."
        .into();
    card.options = vec![
        CardOption {
            key: SAVE.into(),
            label: "Save Script".into(),
            ..Default::default()
        },
        CardOption {
            key: DISMISS.into(),
            label: "No".into(),
            ..Default::default()
        },
    ];
    card.meta = json!({
        "type": META_TYPE,
        "key": key,
        "kind": PROPOSED,
        "name": name,
        "tool": step.tool,
        "draft": shown,
        "sha256": draft.sha256,
        "steps": [hash],
    });
    Ok((key, card))
}

/// Whether a file in `scripts/` of the Workspace at `root` records the candidate `key`.
pub(crate) fn is_saved(root: &Path, key: &str) -> bool {
    Workspace::open(root).is_ok_and(|ws| saved_as(&ws, key).is_some())
}

/// Whether an earlier card (open, saved or dismissed) already covers every one of `steps`.
fn asked_before<'a>(mut cards: impl Iterator<Item = &'a Card>, steps: &[Step]) -> bool {
    let wanted: Vec<String> = steps.iter().map(step_hash).collect();
    cards.any(|c| {
        let had: BTreeSet<&str> = c
            .meta
            .get("steps")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        wanted.iter().all(|h| had.contains(h.as_str()))
    })
}

fn ghost(dirs: &Dirs, session: &str) -> bool {
    SessionId::parse(session).is_ok_and(|id| crate::session::is_ghost(dirs, &id))
}

/// Raises Decision cards for the candidates that the Sessions `ended` took part in. A candidate
/// is asked about once: a dismissed one does not come back.
///
/// At `let Some(at) = c.occurrences.last().map(|o| …`: The latest time it ran.
pub fn raise(
    index: &Index,
    dirs: &Dirs,
    ended: &[String],
    now: OffsetDateTime,
) -> Result<Vec<Card>> {
    if ended.is_empty() {
        return Ok(Vec::new());
    }
    let mut records = index.sessions()?;
    records.sort_by(|a, b| b.id.cmp(&a.id));
    let fresh: BTreeSet<&str> = records
        .iter()
        .filter(|s| s.state == SessionState::Ended && ended.contains(&s.id))
        .filter(|s| now - crate::result::ended_at(s) <= RAISE_WINDOW)
        .filter(|s| !ghost(dirs, &s.id))
        .map(|s| s.id.as_str())
        .collect();
    if fresh.is_empty() {
        return Ok(Vec::new());
    }
    let ws = index.workspace();
    let workspace = workspace_key_of(ws);
    let store = CardStore::new(dirs.cards_file());
    let mut log = store.load()?;
    let ours = |c: &&Card| c.workspace == workspace && is_script(c);
    let mut open = log
        .cards
        .iter()
        .filter(ours)
        .filter(|c| c.is_open() && c.meta["kind"] != PROPOSED)
        .count();
    if open >= MAX_OPEN {
        return Ok(Vec::new());
    }
    let steps: Vec<SessionSteps> = records
        .iter()
        .filter(|s| !ghost(dirs, &s.id))
        .take(LOOK_BACK)
        .filter_map(|s| {
            let path = dirs.events_dir().join(format!("{}.jsonl", s.id));
            SessionSteps::load(&s.id, &path).ok()
        })
        .collect();
    let mut created = Vec::new();
    for c in detect(&steps, &Thresholds::default()) {
        if open >= MAX_OPEN {
            break;
        }
        if c.maybe_secret || !c.sessions().iter().any(|s| fresh.contains(s)) {
            continue;
        }
        let Some(at) = c.occurrences.last().map(|o| o.refs.as_slice()) else {
            continue;
        };
        let Some(session) = at.first().and_then(|r| SessionId::parse(&r.session).ok()) else {
            continue;
        };
        let numbers: Vec<usize> = at.iter().map(|r| r.record).collect();
        let Ok(text) = read_steps(dirs, &session, &numbers) else {
            continue;
        };
        if !reviewable(&text)
            || asked_before(log.cards.iter().filter(ours), &text)
            || saved_as(ws, &c.key).is_some()
        {
            continue;
        }
        let mut card = card_for(&c, &text, at, &workspace);
        card.ticket = records
            .iter()
            .find(|r| r.id == session.as_str())
            .and_then(|r| r.binding.id())
            .map(str::to_owned);
        card.session = Some(session);
        store.append_created(&card)?;
        log.cards.push(card.clone());
        created.push(card);
        open += 1;
    }
    Ok(created)
}

/// The shell calls of a Session's log that are `forms` one after another, each a match.
fn runs_of(dirs: &Dirs, session: &str, forms: &[String]) -> Vec<(OffsetDateTime, Vec<usize>)> {
    let Ok(id) = SessionId::parse(session) else {
        return Vec::new();
    };
    let Ok(tail) = read_from(&dirs.events_dir().join(format!("{id}.jsonl")), 0) else {
        return Vec::new();
    };
    let calls: Vec<(usize, String)> = (0..tail.records.len())
        .filter_map(|record| {
            let at = StepRef {
                session: session.to_owned(),
                record,
            };
            let (tool, text) = call_at(&tail.records, &at)?;
            matches!(tool.as_str(), "Bash" | "PowerShell")
                .then(|| (record, normal_form(&text, tool == "PowerShell")))
        })
        .collect();
    calls
        .windows(forms.len().max(1))
        .filter(|w| w.len() == forms.len() && w.iter().zip(forms).all(|((_, f), want)| f == want))
        .map(|w| {
            (
                tail.records[w[0].0].ts,
                w.iter().map(|(record, _)| *record).collect(),
            )
        })
        .collect()
}

/// A Script card for commands whose normal forms are `forms`, run one after another, taken from
/// the first of `sessions` (newest first) whose log has them. `None` when none has, their text
/// cannot be shown, or a saved Script or a card of another `pattern` covers them.
pub(crate) fn card_for_forms(
    dirs: &Dirs,
    ws: &Workspace,
    cards: &[Card],
    forms: &[String],
    sessions: &[&str],
    pattern: &str,
    again: bool,
) -> Option<Card> {
    let mut occurrences = Vec::new();
    let mut newest = None;
    for session in sessions {
        let found = runs_of(dirs, session, forms);
        for (ts, records) in &found {
            occurrences.push(Occurrence {
                ts: *ts,
                refs: records
                    .iter()
                    .map(|&record| StepRef {
                        session: (*session).to_owned(),
                        record,
                    })
                    .collect(),
            });
        }
        if newest.is_none() {
            newest = occurrences.last().map(|o| o.refs.clone());
        }
    }
    let at = newest?;
    let id = SessionId::parse(&at.first()?.session).ok()?;
    let numbers: Vec<usize> = at.iter().map(|r| r.record).collect();
    let steps = read_steps(dirs, &id, &numbers).ok()?;
    let others: Vec<&Card> = cards
        .iter()
        .filter(|c| is_script(c) && c.meta["pattern"] != pattern)
        .collect();
    let covered = others.iter().any(|c| {
        steps_of(dirs, c).is_ok_and(|had| {
            let had: Vec<String> = had
                .iter()
                .map(|s| normal_form(&s.text, s.tool == "PowerShell"))
                .collect();
            forms.iter().all(|f| had.contains(f))
        })
    });
    let suffix = if again { "-again" } else { "" };
    let key = format!(
        "retro-{}{suffix}",
        &crate::proposals::sha(pattern.as_bytes())[..16]
    );
    if !reviewable(&steps)
        || covered
        || asked_before(others.into_iter(), &steps)
        || saved_as(ws, &key).is_some()
    {
        return None;
    }
    let candidate = Candidate {
        kind: CandidateKind::Repeated,
        key,
        steps: Vec::new(),
        occurrences,
        maybe_secret: false,
    };
    let mut card = card_for(&candidate, &steps, &at, &workspace_key_of(ws));
    card.session = Some(id);
    Some(card)
}

/// The Script file that records the candidate `key`, if any.
fn saved_as(ws: &Workspace, key: &str) -> Option<PathBuf> {
    let read = fs::read_dir(ws.root().join("scripts")).ok()?;
    read.flatten().map(|e| e.path()).find(|p| {
        p.extension().is_some_and(|x| x == "md")
            && fs::read_to_string(p)
                .ok()
                .and_then(|t| crate::primer::frontmatter_value(&t, "key"))
                .as_deref()
                == Some(key)
    })
}

/// This machine's name, reduced to a safe tag.
pub fn machine_tag() -> String {
    let name = gethostname::gethostname().to_string_lossy().into_owned();
    let tag: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(63)
        .collect();
    if tag.is_empty() {
        "unknown".into()
    } else {
        tag
    }
}

/// A code fence that no line of `text` can close.
fn fence(text: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for c in text.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    "`".repeat((longest + 1).max(3))
}

/// The Script file (format: `docs/FORMATS.md`, "Script file").
fn script_text(
    name: &str,
    key: &str,
    kind: &str,
    machine: &str,
    at: OffsetDateTime,
    steps: &[Step],
) -> String {
    let mut out = format!(
        "---\ndescription: \"{name}: {kind}, {}\"\nmachine: \"{machine}\"\nos: \"{}\"\n\
         kind: {kind}\nkey: {key}\ncreated: {}\n---\n\n# {name}\n\n\
         Saved by Kiln from {}, on the machine `{machine}`. Paths \
         and tools may differ on other machines.\n",
        count(steps.len(), "step"),
        std::env::consts::OS,
        format_ts(at),
        if kind == PROPOSED {
            "an agent's proposal"
        } else {
            "a command path seen in Sessions"
        },
    );
    for (n, s) in steps.iter().enumerate() {
        let fence = fence(&s.text);
        let lang = match s.tool.as_str() {
            "Bash" => "bash",
            "PowerShell" => "powershell",
            _ => "text",
        };
        out.push_str(&format!(
            "\n## Step {} ({})\n\n{fence}{lang}\n{}\n{fence}\n",
            n + 1,
            slug_tool(&s.tool),
            s.text
        ));
    }
    out
}

/// The tool name as it may appear in a heading.
fn slug_tool(tool: &str) -> &'static str {
    match tool {
        "Bash" => "Bash",
        "PowerShell" => "PowerShell",
        "Read" => "Read",
        "Glob" => "Glob",
        "Grep" => "Grep",
        _ => "Tool",
    }
}

/// Creates `<dir>/<name>.md`, or `<name>-2.md` and so on: an existing file is never touched.
fn create_new(dir: &Path, name: &str, text: &str) -> Result<PathBuf> {
    fs::create_dir_all(dir).map_err(|e| Error::io("create", dir, e))?;
    for n in 1..1000 {
        let file = if n == 1 {
            format!("{name}.md")
        } else {
            format!("{name}-{n}.md")
        };
        let path = dir.join(file);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => {
                if let Err(e) = f.write_all(text.as_bytes()) {
                    drop(f);
                    let _ = fs::remove_file(&path);
                    return Err(Error::io("write", &path, e));
                }
                return Ok(path);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(Error::io("create", &path, e)),
        }
    }
    Err(Error::Card(format!("too many Scripts named {name}")))
}

/// Writes the Script of an approved card to `scripts/` and brings the skill up to date. Call it
/// only after the user has seen [`steps_of`]. A candidate already saved is left as it is.
///
/// At `let _ = super::skill::refresh(ws);`: Best effort: the Script is saved; the next Session
/// start tries the skill again.
pub fn save(ws: &Workspace, dirs: &Dirs, card: &Card) -> Result<PathBuf> {
    if card.workspace != workspace_key_of(ws) {
        return Err(changed("the card belongs to another Workspace"));
    }
    let steps = steps_of(dirs, card)?;
    let key = meta_text(card, "key")?;
    let kind = meta_text(card, "kind")?;
    let safe = |t: &str| !t.is_empty() && slugify(t) == t;
    if !safe(key) || !safe(kind) {
        return Err(changed("the card is malformed"));
    }
    let path = match saved_as(ws, key) {
        Some(path) => path,
        None => {
            let name = if kind == PROPOSED {
                file_name(meta_text(card, "name")?)
            } else if kind == CandidateKind::Lookup.as_str() {
                script_name(CandidateKind::Lookup, &steps)
            } else {
                script_name(CandidateKind::Repeated, &steps)
            };
            let text = script_text(
                &name,
                key,
                kind,
                &machine_tag(),
                OffsetDateTime::now_utc(),
                &steps,
            );
            let made = create_new(&ws.root().join("scripts"), &name, &text)?;
            let _ = crate::savings::mark(dirs, &format!("Script saved: {name}"));
            made
        }
    };
    let _ = super::skill::refresh(ws);
    Ok(path)
}

#[cfg(test)]
#[path = "card_tests.rs"]
mod tests;
