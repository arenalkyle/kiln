//! The `agent-ready` label: "a Ghost may work on this Ticket" (ADR-0020). The label alone allows
//! nothing, because agents can write Ticket files. The user's yes is kept in local app data beside
//! the Ticket's ID. It covers what was there when they said it (see [`Grant`]): the Ticket's
//! `created` time, so that another file under the same ID does not inherit it, and the repository
//! and folder the Ticket meant. Reading those takes Settings, the index and Ticket files, so call
//! this off the UI thread.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use time::OffsetDateTime;

use super::{Ticket, TicketId, edit_ticket};
use crate::cards::{Card, CardKind, CardOption, CardStore};
use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::events::format_ts;
use crate::index::{Index, IndexedTicket};
use crate::session::{SessionId, workspace_key_of};
use crate::settings::{Repo, Settings};
use crate::ticket::resolve_repo;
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

/// What a yes covers. The body and the other fields of the Ticket are not part of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Grant {
    created: String,
    /// The `repo` that counts, the Ticket's own or a parent's.
    repo: Option<String>,
    /// The folder `repo` means in Settings; `None` also when Settings does not know it.
    path: Option<String>,
}

/// The `repo` that counts for `ticket` and the Ticket that names it.
fn effective_repo(
    dirs: &Dirs,
    ws: &Workspace,
    ticket: &Ticket,
) -> Result<Option<(String, TicketId)>> {
    if let Some(own) = &ticket.repo {
        return Ok(Some((own.clone(), ticket.id.clone())));
    }
    let Some(parent) = &ticket.parent else {
        return Ok(None);
    };
    let mut index = Index::open(ws, dirs)?;
    index.sync()?;
    index.repo_of(parent)
}

fn grant_for(dirs: &Dirs, ticket: &Ticket, repo: Option<&str>) -> Result<Grant> {
    let repos = match repo {
        Some(_) => Settings::load_from(dirs)?.repos,
        None => Vec::new(),
    };
    Ok(grant_in(&repos, ticket, repo))
}

fn grant_in(repos: &[Repo], ticket: &Ticket, repo: Option<&str>) -> Grant {
    let path = match repo {
        Some(value) => resolve_repo(repos, value)
            .ok()
            .map(|r| r.path.to_string_lossy().into_owned()),
        None => None,
    };
    Grant {
        created: format_ts(ticket.created),
        repo: repo.map(str::to_owned),
        path,
    }
}

/// What a yes given now would cover.
fn grant_now(dirs: &Dirs, ws: &Workspace, ticket: &Ticket) -> Result<Grant> {
    let repo = effective_repo(dirs, ws, ticket)?;
    grant_for(dirs, ticket, repo.as_ref().map(|(value, _)| value.as_str()))
}

/// The stored yes, when the Ticket has the label. A value of another shape is no yes.
fn stored(dirs: &Dirs, ws: &Workspace, ticket: &Ticket) -> Option<Grant> {
    if !has_label(&ticket.labels) {
        return None;
    }
    let prefs = TicketPrefs::load(dirs);
    let value = prefs.agent_ready(ws, &ticket.id.to_string())?;
    Grant::deserialize(value)
        .ok()
        .filter(|g| g.created == format_ts(ticket.created))
}

/// Whether a Ghost may work on `ticket`: it has the label, and the user said yes on this PC to
/// the repository and folder it means now.
pub fn is_agent_ready(dirs: &Dirs, ws: &Workspace, ticket: &Ticket) -> bool {
    stored(dirs, ws, ticket)
        .is_some_and(|yes| grant_now(dirs, ws, ticket).is_ok_and(|now| now == yes))
}

/// [`is_agent_ready`] against the `[[repos]]` the caller takes the folder from.
pub(crate) fn is_agent_ready_with(
    dirs: &Dirs,
    ws: &Workspace,
    ticket: &Ticket,
    repos: &[Repo],
) -> bool {
    stored(dirs, ws, ticket).is_some_and(|yes| {
        effective_repo(dirs, ws, ticket).is_ok_and(|repo| {
            grant_in(repos, ticket, repo.as_ref().map(|(v, _)| v.as_str())) == yes
        })
    })
}

/// The repository and the approval of a Ticket, for a view.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GhostState {
    /// The `repo` that counts and the Ticket that names it.
    pub repo: Option<(String, TicketId)>,
    /// [`is_agent_ready`].
    pub allowed: bool,
}

/// [`GhostState`] of `ticket`. A repository that cannot be read counts as none, and allows
/// nothing.
pub fn ghost_state(dirs: &Dirs, ws: &Workspace, ticket: &Ticket) -> GhostState {
    let Ok(repo) = effective_repo(dirs, ws, ticket) else {
        return GhostState::default();
    };
    let allowed = stored(dirs, ws, ticket).is_some_and(|yes| {
        grant_for(dirs, ticket, repo.as_ref().map(|(v, _)| v.as_str())).is_ok_and(|now| now == yes)
    });
    GhostState { repo, allowed }
}

fn record(dirs: &Dirs, ws: &Workspace, id: &str, grant: Option<&Grant>) -> Result<()> {
    let mut prefs = TicketPrefs::load(dirs);
    if grant.is_none() && prefs.agent_ready(ws, id).is_none() {
        return Ok(());
    }
    prefs.set_agent_ready(ws, id, grant.map(|g| json!(g)));
    prefs.save(dirs)
}

fn record_locked(dirs: &Dirs, ws: &Workspace, id: &str, grant: Option<&Grant>) -> Result<()> {
    let _lock = ws.lock(LOCK_TIMEOUT)?;
    record(dirs, ws, id, grant)
}

/// Records the user's yes. Call only for something the user did.
pub fn allow_agent_ready(dirs: &Dirs, ws: &Workspace, ticket: &Ticket) -> Result<()> {
    let grant = grant_now(dirs, ws, ticket)?;
    record_locked(dirs, ws, &ticket.id.to_string(), Some(&grant))
}

/// Takes the yes back, as removing the label does.
pub fn revoke_agent_ready(dirs: &Dirs, ws: &Workspace, id: &str) -> Result<()> {
    record_locked(dirs, ws, id, None)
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
/// An open card that names another repository or folder than the Ticket means now is closed and
/// replaced.
pub fn request_agent_ready(
    dirs: &Dirs,
    ws: &Workspace,
    ticket: &Ticket,
    session: Option<SessionId>,
) -> Result<Card> {
    let grant = grant_now(dirs, ws, ticket)?;
    let _lock = ws.lock(LOCK_TIMEOUT)?;
    let store = CardStore::new(dirs.cards_file());
    let id = ticket.id.to_string();
    let key = workspace_key_of(ws);
    let open = store
        .open_for(&key)?
        .into_iter()
        .find(|c| is_agent_ready_request(c) && c.ticket.as_deref() == Some(id.as_str()));
    if let Some(card) = open {
        if Grant::deserialize(&card.meta).is_ok_and(|asked| asked == grant) {
            return Ok(card);
        }
        store.append_resolved(&card.id, AGENT_READY_NO, OffsetDateTime::now_utc())?;
    }
    let mut card = Card::new(
        CardKind::Decision,
        format!("Let a Ghost work on {id}?"),
        key,
    );
    card.body_md = format!(
        "{}\n\n- Repository: {}\n- Folder: {}\n\nAn agent asked for the `{AGENT_READY_LABEL}` \
         label. A Ghost works without a terminal and ends in a pull request. A yes counts for \
         this repository and folder only.",
        ticket.title,
        grant.repo.as_deref().unwrap_or("none"),
        grant.path.as_deref().unwrap_or("none"),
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
    card.meta = json!(grant);
    card.meta["type"] = Value::from(AGENT_READY_META);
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
    let now = grant_now(dirs, ws, &ticket)?;
    if !Grant::deserialize(&card.meta).is_ok_and(|asked| asked == now) {
        return Err(Error::Card(format!(
            "card {}: {id} means another repository or folder than the card names; ask again",
            card.id
        )));
    }
    if !has_label(&ticket.labels) {
        ticket = edit_ticket(ws, &path, |t| {
            t.labels.push(AGENT_READY_LABEL.to_owned());
            Ok(())
        })?;
    }
    record_locked(dirs, ws, &ticket.id.to_string(), Some(&now))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::settings::Repo;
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

    fn settings(dirs: &Dirs, name: &str, folder: &std::path::Path) {
        let mut s = Settings::load_from(dirs).unwrap();
        s.repos = vec![Repo {
            name: name.into(),
            path: folder.to_path_buf(),
            ..Repo::default()
        }];
        s.save_to(dirs).unwrap();
    }

    fn set_repo(ws: &Workspace, t: &Ticket, repo: &str) -> Ticket {
        edit_ticket(ws, &file(ws, t), |t| {
            t.repo = Some(repo.into());
            Ok(())
        })
        .unwrap()
    }

    #[test]
    fn a_yes_covers_the_repository_and_folder_of_that_moment() {
        let (tmp, ws, dirs) = env();
        settings(&dirs, "web", &tmp.path().join("one"));
        let top = create_ticket_with(&ws, "top", None, |t| t.repo = Some("web".into())).unwrap();
        let child = create_ticket_with(&ws, "child", Some(&top.id), |t| {
            t.labels = vec![AGENT_READY_LABEL.into()];
        })
        .unwrap();
        allow_agent_ready(&dirs, &ws, &child).unwrap();
        assert!(is_agent_ready(&dirs, &ws, &child));

        let edited = edit_ticket(&ws, &file(&ws, &child), |t| {
            t.set_body("another task");
            Ok(())
        })
        .unwrap();
        assert!(is_agent_ready(&dirs, &ws, &edited), "the body may change");

        set_repo(&ws, &top, "api");
        assert!(!is_agent_ready(&dirs, &ws, &child), "parent's repository");
        set_repo(&ws, &top, "web");
        assert!(is_agent_ready(&dirs, &ws, &child));

        settings(&dirs, "web", &tmp.path().join("two"));
        assert!(!is_agent_ready(&dirs, &ws, &child), "Settings folder");
        settings(&dirs, "web", &tmp.path().join("one"));

        let own = set_repo(&ws, &child, "api");
        assert!(!is_agent_ready(&dirs, &ws, &own), "own repository");
        allow_agent_ready(&dirs, &ws, &own).unwrap();
        assert!(is_agent_ready(&dirs, &ws, &own), "no folder is a value too");
        settings(&dirs, "api", &tmp.path().join("one"));
        assert!(!is_agent_ready(&dirs, &ws, &own));
    }

    #[test]
    fn a_yes_kept_as_a_time_only_does_not_count() {
        let (_t, ws, dirs) = env();
        let t = create_ticket_with(&ws, "one", None, |t| {
            t.labels = vec![AGENT_READY_LABEL.into()];
        })
        .unwrap();
        let mut prefs = TicketPrefs::load(&dirs);
        prefs.set_agent_ready(&ws, &t.id.to_string(), Some(json!(format_ts(t.created))));
        prefs.save(&dirs).unwrap();
        assert!(!is_agent_ready(&dirs, &ws, &t));
    }

    #[test]
    fn a_card_names_the_folder_and_is_void_once_it_changes() {
        let (tmp, ws, dirs) = env();
        let (one, two) = (tmp.path().join("one"), tmp.path().join("two"));
        settings(&dirs, "web", &one);
        let t = create_ticket_with(&ws, "one", None, |t| t.repo = Some("web".into())).unwrap();
        let card = request_agent_ready(&dirs, &ws, &t, None).unwrap();
        assert!(card.body_md.contains("Repository: web"), "{}", card.body_md);
        assert!(card.body_md.contains(&one.display().to_string()));
        assert_eq!(card.meta["repo"], "web");
        assert_eq!(card.meta["path"], one.to_string_lossy().as_ref());

        settings(&dirs, "web", &two);
        answer_agent_ready(&ws, &dirs, &card, AGENT_READY_YES, false).unwrap_err();
        assert!(Ticket::read(&file(&ws, &t)).unwrap().labels.is_empty());

        let fresh = request_agent_ready(&dirs, &ws, &t, None).unwrap();
        assert_ne!(fresh.id, card.id);
        let open = CardStore::new(dirs.cards_file())
            .open_for(&workspace_key_of(&ws))
            .unwrap();
        assert_eq!(open.len(), 1, "the stale card is closed");
        answer_agent_ready(&ws, &dirs, &fresh, AGENT_READY_YES, false).unwrap();
        assert!(is_agent_ready(
            &dirs,
            &ws,
            &Ticket::read(&file(&ws, &t)).unwrap()
        ));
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

        // Who answers is the caller's word, not this process's environment.
        let answer = |by_agent| {
            crate::drift::answer_card(&ws, &dirs, &card.id, AGENT_READY_YES, None, by_agent)
        };
        answer(true).unwrap_err();
        answer(false).unwrap();
        let read = Ticket::read(&file(&ws, &t)).unwrap();
        assert_eq!(read.labels, [AGENT_READY_LABEL]);
        assert!(is_agent_ready(&dirs, &ws, &read));
    }
}
