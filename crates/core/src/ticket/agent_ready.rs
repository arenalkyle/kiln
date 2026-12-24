//! The `agent-ready` label: "a Ghost may work on this Ticket" (ADR-0020). The label alone allows
//! nothing, because agents can write Ticket files. The user's yes is kept in local app data beside
//! the Ticket's ID, with the Ticket's `created` time so that another file under the same ID does
//! not inherit it.

use std::time::Duration;

use serde_json::json;

use super::{Ticket, edit_ticket};
use crate::cards::{Card, CardKind, CardOption, CardStore};
use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::events::format_ts;
use crate::index::{Index, IndexedTicket};
use crate::session::{SessionId, workspace_key_of};
use crate::ticket_prefs::TicketPrefs;
use crate::workspace::Workspace;

pub const AGENT_READY_LABEL: &str = "agent-ready";
/// `meta.type` of the card that asks the user whether a Ghost may work on a Ticket.
pub const AGENT_READY_META: &str = "agent_ready";
pub const AGENT_READY_YES: &str = "yes";
pub const AGENT_READY_NO: &str = "no";

const LOCK_TIMEOUT: Duration = Duration::from_secs(10);

/// Labels compare ignoring case, as the index does.
pub fn is_agent_ready_label(label: &str) -> bool {
    label.trim().eq_ignore_ascii_case(AGENT_READY_LABEL)
}

fn has_label(labels: &[String]) -> bool {
    labels.iter().any(|l| is_agent_ready_label(l))
}

/// Whether a Ghost may work on `ticket`: it has the label and the user said yes on this PC.
pub fn is_agent_ready(dirs: &Dirs, ws: &Workspace, ticket: &Ticket) -> bool {
    has_label(&ticket.labels)
        && TicketPrefs::load(dirs).agent_ready(ws, &ticket.id.to_string())
            == Some(format_ts(ticket.created).as_str())
}

fn record(dirs: &Dirs, ws: &Workspace, id: &str, created: Option<&str>) -> Result<()> {
    let mut prefs = TicketPrefs::load(dirs);
    if created.is_none() && prefs.agent_ready(ws, id).is_none() {
        return Ok(());
    }
    prefs.set_agent_ready(ws, id, created);
    prefs.save(dirs)
}

/// Records the user's yes. Call only for something the user did.
pub fn allow_agent_ready(dirs: &Dirs, ws: &Workspace, ticket: &Ticket) -> Result<()> {
    let _lock = ws.lock(LOCK_TIMEOUT)?;
    record(
        dirs,
        ws,
        &ticket.id.to_string(),
        Some(&format_ts(ticket.created)),
    )
}

/// Takes the yes back, as removing the label does.
pub fn revoke_agent_ready(dirs: &Dirs, ws: &Workspace, id: &str) -> Result<()> {
    let _lock = ws.lock(LOCK_TIMEOUT)?;
    record(dirs, ws, id, None)
}

/// Takes the yes back from every Ticket of `tickets` whose label is gone, so that a label removed
/// by hand and written back later asks again. Each file is read again under the Workspace lock.
pub fn forget_unlabelled(dirs: &Dirs, ws: &Workspace, tickets: &[IndexedTicket]) -> Result<()> {
    let prefs = TicketPrefs::load(dirs);
    let gone = tickets
        .iter()
        .filter(|t| !has_label(&t.labels) && prefs.agent_ready(ws, &t.id.to_string()).is_some());
    for t in gone {
        let _lock = ws.lock(LOCK_TIMEOUT)?;
        if Ticket::read(&t.path).is_ok_and(|file| !has_label(&file.labels)) {
            record(dirs, ws, &t.id.to_string(), None)?;
        }
    }
    Ok(())
}

/// Whether `card` asks to let a Ghost work on a Ticket.
pub fn is_agent_ready_request(card: &Card) -> bool {
    card.meta["type"] == AGENT_READY_META
}

/// Raises the card "Let a Ghost work on TIX-4?", or returns the one already open for the Ticket.
pub fn request_agent_ready(
    dirs: &Dirs,
    ws: &Workspace,
    ticket: &Ticket,
    session: Option<SessionId>,
) -> Result<Card> {
    let _lock = ws.lock(LOCK_TIMEOUT)?;
    let store = CardStore::new(dirs.cards_file());
    let id = ticket.id.to_string();
    let key = workspace_key_of(ws);
    let open = store
        .open_for(&key)?
        .into_iter()
        .find(|c| is_agent_ready_request(c) && c.ticket.as_deref() == Some(id.as_str()));
    if let Some(card) = open {
        return Ok(card);
    }
    let mut card = Card::new(
        CardKind::Decision,
        format!("Let a Ghost work on {id}?"),
        key,
    );
    card.body_md = format!(
        "{}\n\nAn agent asked for the `{AGENT_READY_LABEL}` label. A Ghost works without a \
         terminal and ends in a pull request.",
        ticket.title
    );
    let option = |key: &str, label: &str, effect: &str| CardOption {
        key: key.into(),
        label: label.into(),
        effect: Some(effect.into()),
        ..CardOption::default()
    };
    card.options = vec![
        option(
            AGENT_READY_YES,
            "Let it work",
            "Adds the label; a Ghost may work on the Ticket.",
        ),
        option(AGENT_READY_NO, "Not now", "Nothing changes."),
    ];
    card.ticket = Some(id);
    card.session = session;
    card.meta = json!({"type": AGENT_READY_META, "created": format_ts(ticket.created)});
    store.append_created(&card)?;
    Ok(card)
}

/// Carries out the answer to a request card. `by_agent` is whether the answer comes from inside a
/// Session, which may say no and never yes.
pub(crate) fn answer_agent_ready(
    ws: &Workspace,
    dirs: &Dirs,
    card: &Card,
    option: &str,
    by_agent: bool,
) -> Result<()> {
    if option != AGENT_READY_YES {
        return Ok(());
    }
    if by_agent {
        return Err(Error::Card(format!(
            "card {}: only the user can let a Ghost work on a Ticket (answer in Kiln, or where \
             KILN_SESSION is not set)",
            card.id
        )));
    }
    let id = card.ticket.as_deref().unwrap_or_default();
    let mut index = Index::open(ws, dirs)?;
    index.sync()?;
    let path = index.resolve(id)?.path;
    let mut ticket = Ticket::read(&path)?;
    if card.meta["created"].as_str() != Some(format_ts(ticket.created).as_str()) {
        return Err(Error::Card(format!(
            "card {}: {id} is another Ticket than the one asked about",
            card.id
        )));
    }
    if !has_label(&ticket.labels) {
        ticket = edit_ticket(ws, &path, |t| {
            t.labels.push(AGENT_READY_LABEL.to_owned());
            Ok(())
        })?;
    }
    allow_agent_ready(dirs, ws, &ticket)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::ticket::{create_ticket, create_ticket_with};

    fn env() -> (tempfile::TempDir, Workspace, Dirs) {
        let tmp = tempfile::tempdir().unwrap();
        let ws = Workspace::init(tmp.path().join("ws"), "kiln").unwrap();
        let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
        (tmp, ws, dirs)
    }

    fn file(ws: &Workspace, t: &Ticket) -> std::path::PathBuf {
        ws.tickets_dir().join(format!("{}.md", t.id))
    }

    #[test]
    fn a_label_in_the_file_alone_allows_nothing() {
        let (_t, ws, dirs) = env();
        let t = create_ticket_with(&ws, "one", None, |t| t.labels = vec!["Agent-Ready".into()])
            .unwrap();
        assert!(!is_agent_ready(&dirs, &ws, &t));
        allow_agent_ready(&dirs, &ws, &t).unwrap();
        assert!(is_agent_ready(&dirs, &ws, &t));
        let mut other = t.clone();
        other.created -= time::Duration::days(1);
        assert!(!is_agent_ready(&dirs, &ws, &other), "another file, same ID");
        let mut bare = t.clone();
        bare.labels.clear();
        assert!(!is_agent_ready(&dirs, &ws, &bare));
        revoke_agent_ready(&dirs, &ws, &t.id.to_string()).unwrap();
        assert!(!is_agent_ready(&dirs, &ws, &t));
    }

    #[test]
    fn a_label_removed_by_hand_takes_the_yes_with_it() {
        let (_t, ws, dirs) = env();
        let mut t = create_ticket_with(&ws, "one", None, |t| {
            t.labels = vec![AGENT_READY_LABEL.into()];
        })
        .unwrap();
        allow_agent_ready(&dirs, &ws, &t).unwrap();
        t.labels.clear();
        t.save(&file(&ws, &t)).unwrap();
        let mut index = Index::open(&ws, &dirs).unwrap();
        index.sync().unwrap();
        forget_unlabelled(&dirs, &ws, &index.list(&Default::default()).unwrap()).unwrap();
        t.labels = vec![AGENT_READY_LABEL.into()];
        assert!(!is_agent_ready(&dirs, &ws, &t));
    }

    #[test]
    fn only_a_yes_from_outside_a_session_adds_the_label() {
        let (_t, ws, dirs) = env();
        let t = create_ticket(&ws, "one", None).unwrap();
        let card = request_agent_ready(&dirs, &ws, &t, None).unwrap();
        assert_eq!(card.title, format!("Let a Ghost work on {}?", t.id));
        let again = request_agent_ready(&dirs, &ws, &t, None).unwrap();
        assert_eq!(again.id, card.id, "one open card per Ticket");

        answer_agent_ready(&ws, &dirs, &card, AGENT_READY_YES, true).unwrap_err();
        answer_agent_ready(&ws, &dirs, &card, AGENT_READY_NO, false).unwrap();
        let read = Ticket::read(&file(&ws, &t)).unwrap();
        assert!(read.labels.is_empty());

        answer_agent_ready(&ws, &dirs, &card, AGENT_READY_YES, false).unwrap();
        let read = Ticket::read(&file(&ws, &t)).unwrap();
        assert_eq!(read.labels, [AGENT_READY_LABEL]);
        assert!(is_agent_ready(&dirs, &ws, &read));
    }
}
