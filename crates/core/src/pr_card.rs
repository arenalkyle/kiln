//! Pull request cards (ADR-0014): a Decision card with typed facts in `meta`, and what its
//! buttons do (docs/FORMATS.md, "Cards").

use serde_json::{Value, json};
use time::OffsetDateTime;

use crate::cards::{Card, CardKind, CardOption, CardStore, Label, Resolution};
use crate::error::{Error, Result};
use crate::github::{Checks, GhResult, GitHub, PrRef, PrState};
use crate::review::deliver::clean;
use crate::session::SessionId;

/// Longest title (GitHub's own limit) and note kept from what GitHub and `gh` say.
const TITLE_CHARS: usize = 256;
const NOTE_CHARS: usize = 1000;

/// `meta.type` of a pull request card.
pub const PR_META: &str = "pull_request";

/// The option keys of a pull request card.
pub const MERGE: &str = "merge";
pub const DISCARD: &str = "discard";
pub const CHAT: &str = "chat";

/// What a resolved card says happened.
pub const MERGED: &str = "merged";
pub const CLOSED: &str = "closed";

/// The note when the head commit is no longer the one the card showed.
pub const PUSHED_SINCE: &str =
    "A commit was pushed since this card was shown: this is the new state.";
/// The note when the base branch is no longer the one the card showed.
pub const RETARGETED_SINCE: &str =
    "The base branch changed since this card was shown: this is the new state.";
const QUEUED: &str = "GitHub has not merged it yet; it may be waiting in a merge queue.";

/// What of a pull request the user saw when pressing Merge.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
    /// The head commit.
    pub head: String,
    /// The base branch.
    pub base: String,
}

/// What a pull request card shows. The title is the card's own.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PrFacts {
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub base: String,
    /// The head commit the card shows, and the only one Merge takes.
    pub head: String,
    pub added: u64,
    pub removed: u64,
    pub files: u64,
    pub checks: Checks,
    /// GitHub says it cannot be merged.
    pub unmergeable: bool,
    /// Paths of the before and after pictures, never their contents.
    pub before: Option<String>,
    pub after: Option<String>,
    /// Why the last button did not finish, in Kiln's or GitHub's words.
    pub note: Option<String>,
}

impl PrFacts {
    pub fn of(card: &Card) -> Option<Self> {
        let m = &card.meta;
        if m["type"] != PR_META {
            return None;
        }
        let text = |k: &str| m[k].as_str().map(str::to_owned);
        let count = |v: &Value| v.as_u64().unwrap_or(0);
        Some(Self {
            repo: text("repo")?,
            number: m["number"].as_u64()?,
            title: card.title.clone(),
            base: text("base")?,
            head: text("head")?,
            added: count(&m["added"]),
            removed: count(&m["removed"]),
            files: count(&m["files"]),
            checks: Checks {
                passed: count(&m["checks"]["passed"]),
                failed: count(&m["checks"]["failed"]),
                pending: count(&m["checks"]["pending"]),
            },
            unmergeable: m["unmergeable"] == true,
            before: text("before"),
            after: text("after"),
            note: text("note"),
        })
    }

    fn meta(&self) -> Value {
        let mut m = json!({
            "type": PR_META,
            "repo": self.repo,
            "number": self.number,
            "base": self.base,
            "head": self.head,
            "added": self.added,
            "removed": self.removed,
            "files": self.files,
            "checks": {
                "passed": self.checks.passed,
                "failed": self.checks.failed,
                "pending": self.checks.pending,
            },
        });
        if self.unmergeable {
            m["unmergeable"] = json!(true);
        }
        for (key, text) in [
            ("before", &self.before),
            ("after", &self.after),
            ("note", &self.note),
        ] {
            if let Some(text) = text {
                m[key] = json!(text);
            }
        }
        m
    }

    pub fn pr(&self) -> PrRef {
        PrRef {
            repo: self.repo.clone(),
            number: self.number,
        }
    }

    /// What a user looking at these facts sees of the merge.
    pub fn seen(&self) -> Seen {
        Seen {
            head: self.head.clone(),
            base: self.base.clone(),
        }
    }

    /// Why Merge is off, or `None` when it may be pressed.
    pub fn merge_blocked(&self) -> Option<String> {
        let n = |n: u64| if n == 1 { "check" } else { "checks" };
        let Checks {
            failed, pending, ..
        } = self.checks;
        if failed > 0 {
            Some(format!("{failed} {} failed.", n(failed)))
        } else if pending > 0 {
            Some(format!("{pending} {} still running.", n(pending)))
        } else if self.unmergeable {
            Some("GitHub says it cannot be merged.".to_owned())
        } else {
            None
        }
    }
}

pub fn is_pr(card: &Card) -> bool {
    card.meta["type"] == PR_META
}

/// A new open card for `facts`, not yet stored. The caller sets `session`, `ticket` and the one
/// sentence saying what changed (`answer`).
pub fn new_card(workspace: impl Into<String>, facts: &PrFacts) -> Card {
    let mut card = Card::new(CardKind::Decision, facts.title.clone(), workspace);
    card.label = Some(Label::Pr);
    card.options = [
        (
            MERGE,
            "Merge",
            "Merges the pull request into its base branch.",
        ),
        (
            DISCARD,
            "Discard",
            "Closes the pull request and keeps the branch.",
        ),
        (CHAT, "Chat", "Opens the Session; the card stays."),
    ]
    .map(|(key, label, effect)| CardOption {
        key: key.into(),
        label: label.into(),
        effect: Some(effect.into()),
        ..CardOption::default()
    })
    .into();
    card.meta = facts.meta();
    card
}

/// Stores the card for `facts` and returns its id. An open card of the same pull request is
/// brought up to date instead, so that there is only ever one.
pub fn raise(
    store: &CardStore,
    workspace: &str,
    facts: &PrFacts,
    (session, ticket): (Option<SessionId>, &str),
    said: &str,
) -> Result<String> {
    let log = store.load()?;
    let known = log.open().find_map(|c| {
        let old = PrFacts::of(c)?;
        (c.workspace == workspace && old.pr() == facts.pr()).then(|| (c.clone(), old))
    });
    if let Some((card, old)) = known {
        let facts = PrFacts {
            before: old.before,
            after: old.after,
            ..facts.clone()
        };
        return Ok(save(store, card, &facts)?.id);
    }
    let mut card = new_card(workspace, facts);
    card.session = session;
    card.ticket = Some(ticket.to_owned());
    card.answer = Some(clean(said, NOTE_CHARS));
    store.append_created(&card)?;
    Ok(card.id)
}

/// `facts` as GitHub has the pull request now. Checks are asked only while it is open. Pictures
/// and the note stay.
pub fn fetch(gh: &dyn GitHub, facts: &PrFacts) -> GhResult<(PrState, PrFacts)> {
    let pr = facts.pr();
    let view = gh.view(&pr)?;
    let checks = match view.state {
        PrState::Open => gh.checks(&pr)?,
        _ => facts.checks,
    };
    let now = PrFacts {
        title: clean(&view.title, TITLE_CHARS),
        base: view.base,
        head: view.head,
        added: view.added,
        removed: view.removed,
        files: view.files,
        checks,
        unmergeable: view.unmergeable,
        ..facts.clone()
    };
    Ok((view.state, now))
}

/// Stores `facts` on the open card when they differ from what it has.
fn save(store: &CardStore, mut card: Card, facts: &PrFacts) -> Result<Card> {
    let meta = facts.meta();
    if card.title != facts.title || card.meta != meta {
        store.append_updated(&card.id, &facts.title, &meta)?;
        card.title.clone_from(&facts.title);
        card.meta = meta;
    }
    Ok(card)
}

fn with_note(store: &CardStore, card: Card, mut facts: PrFacts, note: String) -> Result<Card> {
    facts.note = Some(clean(&note, NOTE_CHARS));
    save(store, card, &facts)
}

fn resolve(
    store: &CardStore,
    card: Card,
    mut facts: PrFacts,
    option: &str,
    said: &str,
) -> Result<Card> {
    facts.note = None;
    let mut card = save(store, card, &facts)?;
    let at = OffsetDateTime::now_utc();
    store.append_answered(&card.id, option, Some(said), at)?;
    card.resolved = Some(Resolution {
        option_key: option.to_owned(),
        at,
        text: Some(said.to_owned()),
    });
    Ok(card)
}

/// Resolves the card when the pull request is no longer open, whoever ended it.
fn ended(state: PrState) -> Option<(&'static str, &'static str)> {
    match state {
        PrState::Open => None,
        PrState::Merged => Some((MERGE, MERGED)),
        PrState::Closed => Some((DISCARD, CLOSED)),
    }
}

/// Carries out `option` on an open pull request card. The card comes back resolved when the pull
/// request is merged or closed, and open with a note otherwise: GitHub's error, a commit pushed
/// since, or why it cannot be merged yet. [`CHAT`] changes nothing.
pub fn answer(store: &CardStore, card: &Card, option: &str, gh: &dyn GitHub) -> Result<Card> {
    let seen = PrFacts::of(card).map(|f| f.seen()).unwrap_or_default();
    answer_shown(store, card, option, &seen, gh)
}

/// [`answer`] for a user who saw `seen`: only that head commit is merged, and only into that
/// base branch, even when the card has meanwhile taken up newer ones.
pub fn answer_shown(
    store: &CardStore,
    card: &Card,
    option: &str,
    seen: &Seen,
    gh: &dyn GitHub,
) -> Result<Card> {
    if option == CHAT {
        return Ok(card.clone());
    }
    let card = card.clone();
    let shown = PrFacts::of(&card)
        .ok_or_else(|| Error::Card(format!("card {} lacks its pull request", card.id)))?;
    let (state, now) = match fetch(gh, &shown) {
        Ok(found) => found,
        Err(e) => return with_note(store, card, shown, e.to_string()),
    };
    if let Some((option, said)) = ended(state) {
        return resolve(store, card, now, option, said);
    }
    let pr = shown.pr();
    let done = match option {
        MERGE => {
            if now.head != seen.head {
                return with_note(store, card, now, PUSHED_SINCE.to_owned());
            }
            if now.base != seen.base {
                return with_note(store, card, now, RETARGETED_SINCE.to_owned());
            }
            if let Some(why) = now.merge_blocked() {
                return with_note(store, card, now, why);
            }
            gh.merge_method(&pr.repo)
                .and_then(|method| gh.merge(&pr, method, &seen.head))
        }
        DISCARD => gh.close(&pr),
        _ => return Err(Error::Card(format!("no pull request action {option:?}"))),
    };
    match done {
        Ok(()) if option == DISCARD => resolve(store, card, now, DISCARD, CLOSED),
        Ok(()) => match fetch(gh, &shown) {
            Ok((PrState::Open, after)) => with_note(store, card, after, QUEUED.to_owned()),
            _ => resolve(store, card, now, MERGE, MERGED),
        },
        Err(error) => match fetch(gh, &shown) {
            Ok((state, after)) => match ended(state) {
                Some((option, said)) => resolve(store, card, after, option, said),
                None if option == MERGE && after.head != seen.head => {
                    with_note(store, card, after, PUSHED_SINCE.to_owned())
                }
                None => with_note(store, card, after, error.to_string()),
            },
            Err(_) => with_note(store, card, now, error.to_string()),
        },
    }
}

/// Brings an open pull request card up to date. A pull request merged or closed elsewhere
/// resolves it. An error leaves the card as it was, and so does a card that changed while
/// GitHub was being asked: what was written meanwhile is newer. A note saying why Merge was off
/// goes once that no longer holds.
pub fn refresh(store: &CardStore, id: &str, gh: &dyn GitHub) -> Result<Card> {
    let card = store.load()?.find(id)?.clone();
    let Some(shown) = PrFacts::of(&card).filter(|_| card.is_open()) else {
        return Ok(card);
    };
    let (state, mut now) =
        fetch(gh, &shown).map_err(|e| Error::Card(clean(&e.to_string(), NOTE_CHARS)))?;
    let latest = store.load()?.find(id)?.clone();
    if !latest.is_open() || latest.meta != card.meta {
        return Ok(latest);
    }
    if let Some((option, said)) = ended(state) {
        return resolve(store, card, now, option, said);
    }
    let was = shown.merge_blocked();
    if now.note.is_some() && now.note == was && now.merge_blocked() != was {
        now.note = None;
    }
    if now.head != shown.head {
        now.note = Some(PUSHED_SINCE.to_owned());
    }
    save(store, card, &now)
}

#[cfg(test)]
#[path = "pr_card_tests.rs"]
mod tests;
