//! Drift: a Session bound to Ticket A that seems to be working on Ticket B. Detection is pure
//! (signals from prompts, branch names and `kiln` commands); the result is a Decision card the
//! user resolves. Drift never blocks the agent, and Scratch Sessions have none.

use std::collections::HashMap;

use serde_json::{Value, json};
use time::OffsetDateTime;

use crate::cards::{
    ANSWER_TEXT_CHARS, Card, CardKind, CardLog, CardOption, CardStore, DECISION_META, DECLINE,
    OTHER, PASSED, Resolution,
};
use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::events::{KilnEvent, append_line, kiln_line};
use crate::session::{Binding, Detector, SessionRecord};
use crate::ticket::{TicketId, create_ticket_with};
use crate::workspace::Workspace;

/// `meta.type` of drift cards.
pub const META_TYPE: &str = "drift";
/// Longest title of a Ticket created by the `discovered` option.
pub const TITLE_CHARS: usize = 80;

/// What the signals recognise IDs against.
pub struct DriftEnv<'a> {
    /// The Workspace ID prefix (`kiln`).
    pub prefix: &'a str,
    /// Existing Workspace Tickets: lowercase ID to the ID as the Ticket writes it.
    pub known: &'a HashMap<String, String>,
    /// Lowercase ID of each sub-Ticket to that of its parent, where the parent exists.
    pub parents: &'a HashMap<String, String>,
    pub detector: &'a Detector,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriftSource {
    Prompt,
    Branch,
    Command,
}

impl DriftSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Prompt => "prompt",
            Self::Branch => "branch",
            Self::Command => "command",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Drift {
    /// The other Ticket or External ticket.
    pub other: Binding,
    pub source: DriftSource,
    /// The prompt, the branch name or the command that showed it.
    pub hint: String,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Workspace Ticket IDs (`<prefix>-<n>[.<n>...]`, case-insensitive, word-bounded) in `text`,
/// as written, in order. They may not exist as Tickets.
pub fn find_ticket_ids(text: &str, prefix: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let wanted: Vec<char> = prefix.chars().collect();
    let mut found = Vec::new();
    if wanted.is_empty() {
        return found;
    }
    let mut start = 0;
    while start < chars.len() {
        if start > 0 && is_word(chars[start - 1]) {
            start += 1;
            continue;
        }
        let mut i = start;
        let matches_prefix = wanted.iter().all(|w| {
            let ok = chars
                .get(i)
                .is_some_and(|c| c.to_lowercase().eq(w.to_lowercase()));
            i += 1;
            ok
        });
        if !matches_prefix || chars.get(i) != Some(&'-') {
            start += 1;
            continue;
        }
        i += 1;
        let digits = |mut j: usize| {
            let from = j;
            while chars.get(j).is_some_and(char::is_ascii_digit) {
                j += 1;
            }
            (j > from).then_some(j)
        };
        let Some(mut end) = digits(i) else {
            start += 1;
            continue;
        };
        while chars.get(end) == Some(&'.') {
            match digits(end + 1) {
                Some(next) => end = next,
                None => break,
            }
        }
        if chars.get(end).is_some_and(|c| is_word(*c)) {
            start += 1;
            continue;
        }
        found.push(chars[start..end].iter().collect());
        start = end;
    }
    found
}

/// Tickets (known ones only) and External tickets mentioned in `text`: Tickets first, each in
/// order of appearance.
fn mentions(text: &str, env: &DriftEnv<'_>) -> Vec<Binding> {
    let mut out: Vec<Binding> = find_ticket_ids(text, env.prefix)
        .into_iter()
        .filter_map(|raw| env.known.get(&raw.to_lowercase()))
        .map(|canonical| Binding::Ticket(canonical.clone()))
        .collect();
    out.extend(env.detector.detect_all(text));
    out
}

fn same(a: &Binding, b: &Binding) -> bool {
    match (a.id(), b.id()) {
        (Some(x), Some(y)) => x.eq_ignore_ascii_case(y),
        _ => false,
    }
}

/// The first of `found` that is not `bound`; `None` when `bound` is among them or nothing is.
fn other_than(bound: &Binding, found: Vec<Binding>) -> Option<Binding> {
    if found.iter().any(|b| same(b, bound)) {
        return None;
    }
    found.into_iter().next()
}

/// A main-agent prompt that names another Ticket and not the bound one.
pub fn prompt_drift(bound: &Binding, text: &str, env: &DriftEnv<'_>) -> Option<Drift> {
    if *bound == Binding::Scratch {
        return None;
    }
    let other = other_than(bound, mentions(text, env))?;
    let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    Some(Drift {
        other,
        source: DriftSource::Prompt,
        hint: first.trim().to_owned(),
    })
}

/// A branch name that names another Ticket and not the bound one.
pub fn branch_drift(bound: &Binding, branch: &str, env: &DriftEnv<'_>) -> Option<Drift> {
    if *bound == Binding::Scratch {
        return None;
    }
    let other = other_than(bound, mentions(branch, env))?;
    Some(Drift {
        other,
        source: DriftSource::Branch,
        hint: branch.to_owned(),
    })
}

/// The Ticket IDs a shell command passes to `kiln update`, `kiln comment`, `kiln close` or
/// `kiln ac`.
/// Commands are split at `;`, `&`, `|`, parentheses and line breaks; `kiln` must start one.
///
/// At `let mut positional = Vec::new();`: Skip flags (`--workspace <path>` takes a value); the
/// first two words are the subcommand and the ID.
pub fn kiln_targets(command: &str) -> Vec<String> {
    let mut out = Vec::new();
    for segment in command.split([';', '&', '|', '(', ')', '\n']) {
        let tokens: Vec<&str> = segment
            .split_whitespace()
            .map(|t| t.trim_matches(['"', '\'']))
            .collect();
        let Some(first) = tokens.first() else {
            continue;
        };
        let base = first.rsplit(['/', '\\']).next().unwrap_or("");
        if !(base.eq_ignore_ascii_case("kiln") || base.eq_ignore_ascii_case("kiln.exe")) {
            continue;
        }
        let mut positional = Vec::new();
        let mut j = 1;
        while j < tokens.len() && positional.len() < 2 {
            if tokens[j] == "--workspace" {
                j += 1;
            } else if !tokens[j].starts_with('-') {
                positional.push(tokens[j]);
            }
            j += 1;
        }
        if let [sub, id] = positional.as_slice()
            && matches!(*sub, "update" | "comment" | "close" | "ac")
        {
            out.push((*id).to_owned());
        }
    }
    out
}

/// Whether `other` belongs to the plan of `bound`: that plan's parent Ticket or one of its
/// sub-Tickets (`crate::plan`).
fn in_plan(bound: &Binding, other: &str, env: &DriftEnv<'_>) -> bool {
    let Binding::Ticket(id) = bound else {
        return false;
    };
    let id = id.to_lowercase();
    let top = env.parents.get(&id).unwrap_or(&id);
    let other = other.to_lowercase();
    other == *top || env.parents.get(&other) == Some(top)
}

/// A `kiln update|comment|close|ac` command on an existing Ticket outside the bound one's plan.
pub fn command_drift(bound: &Binding, command: &str, env: &DriftEnv<'_>) -> Option<Drift> {
    if *bound == Binding::Scratch || !command.to_lowercase().contains("kiln") {
        return None;
    }
    let other = kiln_targets(command).into_iter().find_map(|raw| {
        let canonical = env.known.get(&raw.to_lowercase())?;
        let b = Binding::Ticket(canonical.clone());
        (!same(&b, bound) && !in_plan(bound, canonical, env)).then_some(b)
    })?;
    Some(Drift {
        other,
        source: DriftSource::Command,
        hint: command.trim().to_owned(),
    })
}

/// 12 hex digits of the ID (the start time): readable, and still a unique Session ID prefix.
pub fn short_id(id: &str) -> &str {
    id.get(..12).unwrap_or(id)
}

/// The Decision card for `drift` on `session`.
///
/// At `let (why, switch) = match drift.source`: A branch or a `kiln` command shows work; a mention
/// in a prompt may be only that.
pub fn drift_card(session: &SessionRecord, drift: &Drift) -> Card {
    let (a, b) = (session.binding.label(), drift.other.label());
    let mut card = Card::new(
        CardKind::Decision,
        format!("Is Session {} now working on {b}?", short_id(&session.id)),
        session.workspace.clone(),
    );
    let (why, switch) = match drift.source {
        DriftSource::Prompt => ("The latest prompt mentions", false),
        DriftSource::Branch => ("The git branch now names", true),
        DriftSource::Command => ("The agent ran a kiln command on", true),
    };
    card.answer = Some(format!("{why} {b}, but this Session is on {a}."));
    let quoted: String = drift.hint.chars().take(200).collect();
    card.body_md = format!(
        "> {quoted}\n\nSession `{}`. The agent is not blocked.",
        session.id
    );
    let option =
        |key: &str, label: String, gives: String, gets: String, effect: String| CardOption {
            key: key.into(),
            label,
            gives: Some(gives),
            gets: Some(gets),
            effect: Some(effect),
            recommended: false,
        };
    card.options = vec![
        option(
            "rebind",
            format!("Switch to {b}"),
            format!("{a} as this Session's Ticket"),
            format!("the work recorded under {b}"),
            format!("Binds this Session to {b}."),
        ),
        option(
            "keep",
            format!("Keep {a}"),
            format!("being asked about {b} again"),
            format!("the Session stays on {a}"),
            format!("Nothing changes, and Kiln stops asking about {b}."),
        ),
        option(
            "discovered",
            "New Ticket".into(),
            format!("{a} as this Session's Ticket"),
            format!("a Ticket discovered from {a}"),
            "Creates that Ticket and switches this Session to it.".into(),
        ),
    ];
    card.options[usize::from(!switch)].recommended = true;
    card.session = crate::session::SessionId::parse(&session.id).ok();
    card.ticket = session.binding.id().map(str::to_owned);
    card.meta = json!({
        "type": META_TYPE,
        "from": session.binding.to_json(),
        "other": drift.other.to_json(),
        "source": drift.source.as_str(),
        "hint": drift.hint,
    });
    card
}

fn is_drift(card: &Card) -> bool {
    card.meta.get("type").and_then(Value::as_str) == Some(META_TYPE)
}

fn other_of(card: &Card) -> Option<Binding> {
    Binding::from_json(card.meta.get("other")?)
}

/// True when a drift card for `session` and `other` is open, was resolved with `keep`, or passed.
pub fn suppressed(log: &CardLog, session: &str, other: &Binding) -> bool {
    log.cards.iter().any(|c| {
        is_drift(c)
            && c.session.as_ref().is_some_and(|s| s.as_str() == session)
            && other_of(c).is_some_and(|o| same(&o, other))
            && c.resolved
                .as_ref()
                .is_none_or(|r| r.option_key == "keep" || r.option_key == PASSED)
    })
}

fn title_from(hint: &str) -> String {
    let line = hint.lines().next().unwrap_or("").trim();
    let mut title: String = line.chars().take(TITLE_CHARS).collect();
    title.truncate(title.trim_end().len());
    title
}

fn rebind(dirs: &Dirs, session: &str, binding: Binding) -> Result<()> {
    let path = dirs.events_dir().join(format!("{session}.jsonl"));
    append_line(
        &path,
        &kiln_line(
            session,
            OffsetDateTime::now_utc(),
            &KilnEvent::SessionRebound { binding },
        ),
    )
}

/// Resolves the open card `id` (or unique prefix) with `option`: runs what the option means,
/// then records the resolution. Returns the card as resolved.
///
/// Drift cards: `rebind` binds the Session to the other ticket, `keep` only records the call
/// (no further drift cards for that ticket in that Session), `discovered` creates a Ticket
/// (title: first line of the prompt, at most [`TITLE_CHARS`] characters; `discovered_from` the
/// bound Ticket) and binds the Session to it. Rebinding writes a `session_rebound` log line.
/// Result cards (8.1): `attach` appends the result to the Working Doc (see [`crate::attach`]),
/// `dismiss` only records the call. Review finding cards (9.2): `accept` queues the finding for
/// delivery to the Session's terminal (see [`crate::review::deliver`]), `dismiss` only records the
/// call and keeps the finding from coming back (see [`crate::review::cards::cards_for`]). Script
/// cards (11.2): `save` writes the command shown to the Workspace `scripts/`, `dismiss` only
/// records the call (see [`crate::scripts::card`]); the caller must have shown the user the text
/// from [`crate::scripts::card::steps_of`]. Pull request cards (ADR-0014) run `gh` and may stay
/// open (see [`crate::pr_card::answer`]), so call this off the UI thread.
pub fn resolve_card(ws: &Workspace, dirs: &Dirs, id: &str, option: &str) -> Result<Card> {
    answer_card(ws, dirs, id, option, None, false)
}

/// [`resolve_card`] with the user's text. `by_agent` is whether the caller runs inside a Session:
/// it may not allow a Ghost (ADR-0020), and on a pull request card it may only chat. Only agent
/// Decision cards (ADR-0014) take text; they also take [`OTHER`] (text needed) and [`DECLINE`],
/// and their answer is queued for the Session. Proposals (ADR-0022, [`crate::proposals`]) are
/// answered by the user alone; `text` is the new name for a Skill or a hook's script.
///
/// At `crate::scripts::card::save(ws, dirs, &card)?;`: Saved before the card is resolved: a refusal
/// (the command changed) leaves it open.
///
/// At `crate::review::deliver::DeliveryStore::for_dirs(di …`: Queued before the card is resolved: a
/// failure leaves the card open, a retry queues once.
///
/// At `crate::review::deliver::DeliveryStore::for_dirs(di …`: Queued before the card is resolved,
/// as findings are.
pub fn answer_card(
    ws: &Workspace,
    dirs: &Dirs,
    id: &str,
    option: &str,
    text: Option<&str>,
    by_agent: bool,
) -> Result<Card> {
    let store = CardStore::new(dirs.cards_file());
    let mut log = store.load()?;
    let mut _lock = None;
    if crate::result::is_result(log.find(id)?) {
        _lock = Some(crate::decide::lock(&store)?);
        log = store.load()?;
    }
    let card = log.find(id)?.clone();
    if !card.is_open() {
        return Err(Error::Card(format!("card {} is already resolved", card.id)));
    }
    let decision = card.meta["type"] == DECISION_META;
    let text = text.map(str::trim).filter(|t| !t.is_empty());
    if let Some(t) = text {
        if !decision && !crate::proposals::is_proposal(&card) {
            return Err(Error::Card(format!("card {} takes no text", card.id)));
        }
        let length = t.chars().count();
        if length > ANSWER_TEXT_CHARS {
            return Err(Error::Card(format!(
                "the text has {length} characters, at most {ANSWER_TEXT_CHARS}"
            )));
        }
    }
    if option == OTHER && decision && text.is_none() {
        return Err(Error::Card(format!("{OTHER:?} needs a text")));
    }
    if !(card.has_option(option) || decision && (option == OTHER || option == DECLINE)) {
        let mut keys: Vec<&str> = card.options.iter().map(|o| o.key.as_str()).collect();
        if decision {
            keys.extend([OTHER, DECLINE]);
        }
        return Err(Error::Card(format!(
            "card {} has no option {option:?} (options: {})",
            card.id,
            keys.join(", ")
        )));
    }
    if crate::pr_card::is_pr(&card) {
        if by_agent && option != crate::pr_card::CHAT {
            return Err(Error::Card(format!(
                "card {} is a pull request: only the user merges or discards it",
                card.id
            )));
        }
        let gh = crate::github::GhCli::default();
        return crate::pr_card::answer(&store, &card, option, &gh);
    }
    if by_agent && option == crate::ghost::YES && crate::ghost::is_permission_request(&card) {
        return Err(Error::Card(format!(
            "card {}: only the user can allow a Ghost what was refused",
            card.id
        )));
    }
    if by_agent && crate::proposals::is_proposed(&card) {
        return Err(Error::Card(format!(
            "card {} is a proposal: only the user saves it or says no",
            card.id
        )));
    }
    let mut saved_meta = None;
    if crate::proposals::is_proposal(&card) {
        saved_meta = Some(crate::proposals::carry_out(
            &store, dirs, &card, option, text,
        )?);
    }
    if crate::result::is_result(&card) && option == "attach" {
        crate::attach::attach_card(ws, dirs, &card)?;
    }
    if crate::scripts::card::is_script(&card) && option == crate::scripts::card::SAVE {
        crate::scripts::card::save(ws, dirs, &card)?;
    }
    if crate::review::cards::is_finding(&card) && option == "accept" {
        crate::review::deliver::DeliveryStore::for_dirs(dirs).queue(&card)?;
    }
    if crate::ticket::is_agent_ready_request(&card) {
        crate::ticket::answer_agent_ready(ws, dirs, &card, option, by_agent)?;
    }
    if is_drift(&card) {
        let session = card.session.as_ref().map(|s| s.as_str().to_owned());
        let other =
            other_of(&card).ok_or_else(|| Error::Card("drift card lacks its ticket".into()))?;
        match (option, session) {
            ("rebind", Some(session)) => rebind(dirs, &session, other)?,
            ("discovered", Some(session)) => {
                let hint = card.meta.get("hint").and_then(Value::as_str).unwrap_or("");
                let from = card.meta.get("from").and_then(Binding::from_json);
                let from_label = from.as_ref().map_or_else(String::new, Binding::label);
                let mut title = if card.meta.get("source").and_then(Value::as_str) == Some("prompt")
                {
                    title_from(hint)
                } else {
                    String::new()
                };
                if title.is_empty() {
                    title = format!("Follow-up from {from_label}: {}", other.label());
                }
                let created = create_ticket_with(ws, title, None, |t| {
                    if let Some(Binding::Ticket(a)) = &from
                        && let Ok(a) = TicketId::parse(a)
                    {
                        t.discovered_from.push(a);
                    }
                    t.set_body(&format!(
                        "Discovered while working on {from_label} (Session {session}).\n"
                    ));
                })?;
                rebind(dirs, &session, Binding::Ticket(created.id.to_string()))?;
            }
            _ => {}
        }
    }
    let at = OffsetDateTime::now_utc();
    let mut done = card;
    if let Some(meta) = saved_meta {
        done.meta = meta;
    }
    done.resolved = Some(Resolution {
        option_key: option.to_owned(),
        at,
        text: text.map(str::to_owned),
    });
    if decision {
        crate::review::deliver::DeliveryStore::for_dirs(dirs).queue(&done)?;
    }
    store.append_answered(&done.id, option, text, at)?;
    Ok(done)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::settings::ExternalPrefix;

    fn env_parts() -> (HashMap<String, String>, Detector) {
        let known = ["kiln-1", "kiln-2", "kiln-3.1"]
            .iter()
            .map(|id| (id.to_string(), id.to_string()))
            .collect();
        let detector = Detector::new(&[ExternalPrefix {
            prefix: "UX".into(),
            url_template: "https://x.test/{id}".into(),
        }]);
        (known, detector)
    }

    fn ticket(id: &str) -> Binding {
        Binding::Ticket(id.into())
    }

    #[test]
    fn ticket_ids_are_found_with_boundaries_and_dots() {
        let ids = |t: &str| find_ticket_ids(t, "kiln");
        assert_eq!(ids("fix kiln-12."), ["kiln-12"]);
        assert_eq!(ids("see KILN-3.1, and (kiln-4)"), ["KILN-3.1", "kiln-4"]);
        assert_eq!(ids("feature/kiln-7-login"), ["kiln-7"]);
        assert_eq!(ids("kiln-1.2.3x"), Vec::<String>::new());
        for none in [
            "", "xkiln-1", "kiln-", "kiln1", "kilnn-1", "kiln-1a", "_kiln-1",
        ] {
            assert!(ids(none).is_empty(), "{none:?}");
        }
        assert!(find_ticket_ids("kiln-1", "").is_empty());
    }

    /// At `assert!(matches!`: External IDs count too.
    ///
    /// At `assert_eq!(prompt_drift(&a, "kiln-2 and KILN-1 …`: The bound Ticket among the mentions,
    /// unknown IDs, no IDs: no drift.
    #[test]
    fn prompt_signal() {
        let (known, detector) = env_parts();
        let env = DriftEnv {
            prefix: "kiln",
            known: &known,
            parents: &HashMap::new(),
            detector: &detector,
        };
        let a = ticket("kiln-1");
        let d = prompt_drift(&a, "Please do kiln-2 now\nmore", &env).unwrap();
        assert_eq!(d.other, ticket("kiln-2"));
        assert_eq!(
            (d.source, d.hint.as_str()),
            (DriftSource::Prompt, "Please do kiln-2 now")
        );
        assert!(matches!(
            prompt_drift(&a, "fix UX-9", &env).unwrap().other,
            Binding::External { ref id, .. } if id == "UX-9"
        ));
        assert_eq!(prompt_drift(&a, "kiln-2 and KILN-1 together", &env), None);
        assert_eq!(prompt_drift(&a, "kiln-99 does not exist", &env), None);
        assert_eq!(prompt_drift(&a, "just continue", &env), None);
        assert_eq!(prompt_drift(&Binding::Scratch, "kiln-2", &env), None);
        let ext = detector.detect("UX-1").unwrap();
        assert_eq!(
            prompt_drift(&ext, "now kiln-2", &env).unwrap().other,
            ticket("kiln-2")
        );
        assert_eq!(prompt_drift(&ext, "UX-1 and kiln-2", &env), None);
    }

    #[test]
    fn branch_signal() {
        let (known, detector) = env_parts();
        let env = DriftEnv {
            prefix: "kiln",
            known: &known,
            parents: &HashMap::new(),
            detector: &detector,
        };
        let a = ticket("kiln-1");
        let d = branch_drift(&a, "feature/kiln-2-other", &env).unwrap();
        assert_eq!((d.other, d.source), (ticket("kiln-2"), DriftSource::Branch));
        assert_eq!(branch_drift(&a, "feature/kiln-1-same", &env), None);
        assert_eq!(branch_drift(&a, "main", &env), None);
    }

    /// At `for cmd in`: Own Ticket, read-only commands, unknown Tickets and other programs: no
    /// drift.
    #[test]
    fn command_signal() {
        let (known, detector) = env_parts();
        let env = DriftEnv {
            prefix: "kiln",
            known: &known,
            parents: &HashMap::new(),
            detector: &detector,
        };
        let a = ticket("kiln-1");
        for cmd in [
            "kiln update kiln-2 --state done",
            "cd x && kiln comment KILN-2 \"hello\"",
            "kiln --workspace /w close kiln-2 --reason ok",
            "/usr/bin/kiln.exe update 'kiln-2'",
        ] {
            let d = command_drift(&a, cmd, &env).unwrap_or_else(|| panic!("{cmd}"));
            assert_eq!(
                (d.other, d.source),
                (ticket("kiln-2"), DriftSource::Command)
            );
        }
        for cmd in [
            "kiln update kiln-1 --state done",
            "kiln show kiln-2",
            "kiln ready",
            "kiln update kiln-99",
            "echo kiln update kiln-2",
            "git commit -m 'kiln-2'",
        ] {
            assert_eq!(command_drift(&a, cmd, &env), None, "{cmd}");
        }
        assert_eq!(
            kiln_targets("kiln close kiln-2; kiln update kiln-3.1"),
            ["kiln-2", "kiln-3.1"]
        );
    }

    #[test]
    fn titles_are_one_line_and_short() {
        assert_eq!(title_from("  Fix the thing\nsecond"), "Fix the thing");
        assert_eq!(title_from(&"x".repeat(200)).chars().count(), TITLE_CHARS);
        assert_eq!(title_from(""), "");
        assert_eq!(short_id("0123456789abcdef0123"), "0123456789ab");
    }
}
