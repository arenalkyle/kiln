//! Shared-checkout warning: two running Sessions in the same working tree. One Decision card per
//! pair, never blocking. Linked worktrees are different working trees, so they never warn.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::cards::{Card, CardKind, CardLog, CardOption, CardStore};
use crate::dirs::Dirs;
use crate::drift::short_id;
use crate::error::Result;
use crate::events::SnapKind;
use crate::index::Index;
use crate::session::{SessionId, SessionState};

/// `meta.type` of shared-checkout cards.
pub const META_TYPE: &str = "shared_checkout";

/// True for a shared-checkout card.
pub fn is_shared(card: &Card) -> bool {
    card.meta.get("type").and_then(Value::as_str) == Some(META_TYPE)
}

/// The Session IDs a shared-checkout card is about.
pub fn sessions_of(card: &Card) -> Vec<String> {
    card.meta
        .get("sessions")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// Session IDs named by an open shared-checkout card (chips show a warning for them).
pub fn warned_sessions(cards: &[Card]) -> std::collections::HashSet<String> {
    cards
        .iter()
        .filter(|c| c.is_open() && is_shared(c))
        .flat_map(sessions_of)
        .collect()
}

fn pair_exists(log: &CardLog, a: &str, b: &str) -> bool {
    log.cards.iter().any(|c| {
        is_shared(c) && {
            let s = sessions_of(c);
            s.len() == 2 && s[0] == a && s[1] == b
        }
    })
}

/// The card for Sessions `older` and `newer` (newest bound last) sharing `repo`.
pub fn card(workspace: &str, repo: &str, older: &str, newer: &str, ticket: Option<&str>) -> Card {
    let mut card = Card::new(
        CardKind::Decision,
        format!(
            "Sessions {} and {} share the checkout {repo}",
            short_id(older),
            short_id(newer)
        ),
        workspace,
    );
    card.body_md = format!(
        "Sessions `{older}` and `{newer}` are both running in `{repo}`, so their edits mix in one \
         working tree and their diffs overlap. Neither is blocked.\n\n\
         To separate them, end one and start it again with **Use worktree**: it then works in its \
         own folder on the branch `kiln/<ticket>`. Kiln does not move a running Session."
    );
    card.options = vec![
        CardOption {
            key: "worktree".into(),
            label: "Start the newer one in a worktree next time".into(),
        },
        CardOption {
            key: "ignore".into(),
            label: "Ignore, they do not conflict".into(),
        },
    ];
    card.session = SessionId::parse(newer).ok();
    card.ticket = ticket.map(str::to_owned);
    card.meta = json!({"type": META_TYPE, "repo": repo, "sessions": [older, newer]});
    card
}

/// Raises a card for every pair of running Sessions of this Workspace that share a working tree
/// and have none yet. Needs no git: the working tree is recorded in each Session's start
/// snapshot, so Sessions without one are not compared.
pub fn raise(index: &Index, dirs: &Dirs) -> Result<Vec<Card>> {
    let running: Vec<_> = index
        .sessions()?
        .into_iter()
        .filter(|s| s.state != SessionState::Ended)
        .collect();
    if running.len() < 2 {
        return Ok(Vec::new());
    }
    let mut by_repo: BTreeMap<String, Vec<(String, Option<String>)>> = BTreeMap::new();
    for s in &running {
        let start = index
            .snapshots(&s.id)?
            .into_iter()
            .find(|r| r.kind == SnapKind::Start && r.is_ok());
        if let Some(start) = start {
            by_repo
                .entry(start.repo)
                .or_default()
                .push((s.id.clone(), s.binding.id().map(str::to_owned)));
        }
    }
    let store = CardStore::new(dirs.cards_file());
    let mut log: Option<CardLog> = None;
    let mut created = Vec::new();
    for (repo, mut group) in by_repo {
        if group.len() < 2 {
            continue;
        }
        // Session IDs sort by start time: oldest first.
        group.sort();
        for (i, (older, _)) in group.iter().enumerate() {
            for (newer, ticket) in &group[i + 1..] {
                let log = match &mut log {
                    Some(l) => l,
                    None => log.insert(store.load()?),
                };
                if pair_exists(log, older, newer) {
                    continue;
                }
                let key = crate::session::workspace_key_of(index.workspace());
                let card = card(&key, &repo, older, newer, ticket.as_deref());
                store.append_created(&card)?;
                log.cards.push(card.clone());
                created.push(card);
            }
        }
    }
    Ok(created)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn warned_sessions_come_from_open_cards_only() {
        let open = card("/w", "/r", "a", "b", None);
        let mut done = card("/w", "/r", "c", "d", None);
        done.resolved = Some(crate::cards::Resolution {
            option_key: "ignore".into(),
            at: time::OffsetDateTime::UNIX_EPOCH,
        });
        let warned = warned_sessions(&[open, done]);
        assert!(warned.contains("a") && warned.contains("b"));
        assert!(!warned.contains("c"));
    }
}
