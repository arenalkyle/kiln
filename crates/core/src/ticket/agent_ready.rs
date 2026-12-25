//! The `agent-ready` label: "a Ghost may work on this Ticket" (ADR-0020). The label alone allows
//! nothing, because agents can write Ticket files. The user's yes is kept in local app data beside
//! the Ticket's ID. It covers what was there when they said it (see [`Grant`]): the Ticket's
//! `created` time, so that another file under the same ID does not inherit it, and the repository
//! and folder the Ticket meant. Reading those takes Settings, the index and Ticket files, so call
//! this off the UI thread.

use std::collections::{BTreeMap, BTreeSet};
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
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Grant {
    created: String,
    /// The `repo` that counts, the Ticket's own or a parent's.
    repo: Option<String>,
    /// The folder `repo` means in Settings; `None` also when Settings does not know it.
    path: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    covers: BTreeMap<String, String>,
}

impl PartialEq for Grant {
    fn eq(&self, other: &Self) -> bool {
        (&self.created, &self.repo, &self.path) == (&other.created, &other.repo, &other.path)
    }
}

impl Eq for Grant {}

fn repo_in(index: &Index, ticket: &Ticket) -> Result<Option<(String, TicketId)>> {
    if let Some(own) = &ticket.repo {
        return Ok(Some((own.clone(), ticket.id.clone())));
    }
    match &ticket.parent {
        Some(parent) => index.repo_of(parent),
        None => Ok(None),
    }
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
    if ticket.parent.is_none() {
        return Ok(None);
    }
    repo_in(&synced(dirs, ws)?, ticket)
}

fn synced(dirs: &Dirs, ws: &Workspace) -> Result<Index> {
    let mut index = Index::open(ws, dirs)?;
    index.sync()?;
    Ok(index)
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
        covers: BTreeMap::new(),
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

/// Whether a Ghost may work on `ticket`: the user said yes on this PC to it, or to a Ticket
/// above it, for the repository and folder it means now (see [`allowed_by`]).
pub fn is_agent_ready(dirs: &Dirs, ws: &Workspace, ticket: &Ticket) -> bool {
    Settings::load_from(dirs).is_ok_and(|s| is_agent_ready_with(dirs, ws, ticket, &s.repos))
}

/// [`is_agent_ready`] against the `[[repos]]` the caller takes the folder from.
pub(crate) fn is_agent_ready_with(
    dirs: &Dirs,
    ws: &Workspace,
    ticket: &Ticket,
    repos: &[Repo],
) -> bool {
    allowing(dirs, ws, ticket, repos).is_some()
}

fn allowing(dirs: &Dirs, ws: &Workspace, ticket: &Ticket, repos: &[Repo]) -> Option<TicketId> {
    if ticket.parent.is_none() && stored(dirs, ws, ticket).is_none() {
        return None;
    }
    allowed_by(dirs, ws, &synced(dirs, ws).ok()?, ticket, repos)
}

fn meant(index: &Index, ticket: &Ticket, repos: &[Repo]) -> Option<Grant> {
    let repo = repo_in(index, ticket).ok()?;
    let value = repo.as_ref().map(|(value, _)| value.as_str());
    Some(grant_in(repos, ticket, value))
}

fn above(index: &Index, ticket: &Ticket) -> Vec<Ticket> {
    let mut chain: Vec<Ticket> = Vec::new();
    let mut next = ticket.parent.clone();
    while let Some(id) = next {
        if id == ticket.id || chain.iter().any(|t| t.id == id) {
            break;
        }
        let found = index.resolve(&id.to_string()).ok();
        let Some(parent) = found
            .filter(|f| f.id == id)
            .and_then(|f| Ticket::read(&f.path).ok())
        else {
            break;
        };
        next = parent.parent.clone();
        chain.push(parent);
    }
    chain
}

fn below(index: &Index, id: &TicketId) -> Result<Vec<Ticket>> {
    let mut seen = BTreeSet::from([id.to_string()]);
    let mut open = vec![id.clone()];
    let mut found = Vec::new();
    while let Some(next) = open.pop() {
        for child in index.children(&next)? {
            if !seen.insert(child.id.to_string()) {
                continue;
            }
            if let Ok(ticket) = Ticket::read(&child.path) {
                found.push(ticket);
            }
            open.push(child.id);
        }
    }
    Ok(found)
}

fn yeses_above<'a>(
    dirs: &'a Dirs,
    ws: &'a Workspace,
    index: &'a Index,
    ticket: &Ticket,
    repos: &'a [Repo],
) -> impl Iterator<Item = (TicketId, Grant)> + 'a {
    above(index, ticket).into_iter().filter_map(move |parent| {
        let yes = stored(dirs, ws, &parent)?;
        (meant(index, &parent, repos)? == yes).then_some((parent.id, yes))
    })
}

fn continues(id: &TicketId, top: &TicketId) -> bool {
    id.prefix().eq_ignore_ascii_case(top.prefix())
        && id.numbers().len() > top.numbers().len()
        && id.numbers().starts_with(top.numbers())
}

fn covering(top: &TicketId, tickets: &[Ticket]) -> BTreeMap<String, String> {
    tickets
        .iter()
        .filter(|t| t.id != *top && !continues(&t.id, top))
        .map(|t| (t.id.to_string(), format_ts(t.created)))
        .collect()
}

fn switched_off(off: &[String], index: &Index, ticket: &Ticket) -> bool {
    if off.is_empty() {
        return false;
    }
    let chain = above(index, ticket);
    off.iter().any(|o| {
        ticket.id.to_string().eq_ignore_ascii_case(o)
            || TicketId::parse(o).is_ok_and(|top| continues(&ticket.id, &top))
            || chain
                .iter()
                .any(|t| t.id.to_string().eq_ignore_ascii_case(o))
    })
}

fn on_below(dirs: &Dirs, ws: &Workspace, index: &Index, id: &TicketId) -> Result<Vec<Ticket>> {
    let off = TicketPrefs::load(dirs).ghost_off(ws);
    let mut found = below(index, id)?;
    found.retain(|t| !switched_off(&off, index, t));
    Ok(found)
}

const LEFT: &str = "ghost_left";
const HELD: &str = "ghost_held";

fn marked(prefs: &TicketPrefs, ws: &Workspace, ticket: &Ticket, name: &str) -> bool {
    prefs.mark(ws, &ticket.id.to_string(), name) == Some(format_ts(ticket.created).as_str())
}

fn mark(prefs: &mut TicketPrefs, ws: &Workspace, ticket: &Ticket, name: &str) -> bool {
    if marked(prefs, ws, ticket, name) {
        return false;
    }
    let at = Some(format_ts(ticket.created));
    prefs.set_mark(ws, &ticket.id.to_string(), name, at);
    true
}

fn release(dirs: &Dirs, ws: &Workspace, index: &Index, ticket: &Ticket) -> Result<()> {
    let mut freed = below(index, &ticket.id)?;
    freed.push(ticket.clone());
    let _lock = ws.lock(LOCK_TIMEOUT)?;
    let mut prefs = TicketPrefs::load(dirs);
    let mut changed = false;
    for t in &freed {
        let id = t.id.to_string();
        for name in [LEFT, HELD] {
            if prefs.mark(ws, &id, name).is_some() {
                prefs.set_mark(ws, &id, name, None);
                changed = true;
            }
        }
    }
    if changed {
        prefs.save(dirs)?;
    }
    Ok(())
}

pub fn is_switched_off(dirs: &Dirs, ws: &Workspace, ticket: &Ticket) -> Result<bool> {
    let off = TicketPrefs::load(dirs).ghost_off(ws);
    Ok(!off.is_empty() && switched_off(&off, &synced(dirs, ws)?, ticket))
}

pub fn hold_taken(dirs: &Dirs, ws: &Workspace, ticket: &Ticket) -> Result<()> {
    let mut taken = below(&synced(dirs, ws)?, &ticket.id)?;
    taken.push(ticket.clone());
    let _lock = ws.lock(LOCK_TIMEOUT)?;
    let mut prefs = TicketPrefs::load(dirs);
    for t in &taken {
        mark(&mut prefs, ws, t, HELD);
    }
    prefs.save(dirs)
}

pub(crate) fn allowed_by(
    dirs: &Dirs,
    ws: &Workspace,
    index: &Index,
    ticket: &Ticket,
    repos: &[Repo],
) -> Option<TicketId> {
    let prefs = TicketPrefs::load(dirs);
    if marked(&prefs, ws, ticket, HELD) || switched_off(&prefs.ghost_off(ws), index, ticket) {
        return None;
    }
    let now = meant(index, ticket, repos)?;
    if stored(dirs, ws, ticket).is_some_and(|yes| yes == now) {
        return Some(ticket.id.clone());
    }
    let id = ticket.id.to_string();
    let chain = above(index, ticket);
    let left = marked(&prefs, ws, ticket, LEFT);
    let (top, yes) = yeses_above(dirs, ws, index, ticket, repos).find(|(top, yes)| {
        continues(&ticket.id, top)
            || yes.covers.get(&id) == Some(&now.created)
            || !left
                && chain.iter().take_while(|a| a.id != *top).any(|a| {
                    continues(&ticket.id, &a.id)
                        && yes.covers.get(&a.id.to_string()) == Some(&format_ts(a.created))
                })
    })?;
    ((&yes.repo, &yes.path) == (&now.repo, &now.path)).then_some(top)
}

fn moved_away(index: &Index, id: &str, top: &str) -> Option<Ticket> {
    let found = index.resolve(id).ok()?;
    let ticket = Ticket::read(&found.path).ok()?;
    let chain = above(index, &ticket);
    let away = chain.last().unwrap_or(&ticket).parent.is_none()
        && !chain
            .iter()
            .any(|t| t.id.to_string().eq_ignore_ascii_case(top));
    away.then_some(ticket)
}

pub fn forget_moved(dirs: &Dirs, ws: &Workspace) -> Result<()> {
    let covering_any = |prefs: &TicketPrefs| {
        prefs
            .agent_ready_all(ws)
            .into_iter()
            .filter_map(|(top, value)| Some((top, Grant::deserialize(value).ok()?)))
            .filter(|(_, grant)| !grant.covers.is_empty())
            .collect::<Vec<_>>()
    };
    if covering_any(&TicketPrefs::load(dirs)).is_empty() {
        return Ok(());
    }
    let index = synced(dirs, ws)?;
    let tickets = index.list(&Default::default())?;
    let _lock = ws.lock(LOCK_TIMEOUT)?;
    let mut prefs = TicketPrefs::load(dirs);
    let mut changed = false;
    for (top, mut grant) in covering_any(&prefs) {
        let before = grant.covers.len();
        grant
            .covers
            .retain(|id, _| moved_away(&index, id, &top).is_none());
        if grant.covers.len() != before {
            prefs.set_agent_ready(ws, &top, Some(json!(grant)));
            changed = true;
        }
        for covered in grant.covers.keys() {
            let Ok(parent) = TicketId::parse(covered) else {
                continue;
            };
            for t in tickets.iter().filter(|t| continues(&t.id, &parent)) {
                if let Some(stray) = moved_away(&index, &t.id.to_string(), covered) {
                    changed |= mark(&mut prefs, ws, &stray, LEFT);
                }
            }
        }
    }
    if changed {
        prefs.save(dirs)?;
    }
    Ok(())
}

pub fn is_below_a_yes(dirs: &Dirs, ws: &Workspace, ticket: &Ticket) -> Result<bool> {
    let repos = Settings::load_from(dirs)?.repos;
    let index = synced(dirs, ws)?;
    Ok(yeses_above(dirs, ws, &index, ticket, &repos)
        .next()
        .is_some())
}

pub fn cover_moved(dirs: &Dirs, ws: &Workspace, ticket: &Ticket) -> Result<()> {
    let repos = Settings::load_from(dirs)?.repos;
    let index = synced(dirs, ws)?;
    release(dirs, ws, &index, ticket)?;
    let Some((top, yes)) = yeses_above(dirs, ws, &index, ticket, &repos).next() else {
        return Ok(());
    };
    let Some(now) = meant(&index, ticket, &repos) else {
        return Ok(());
    };
    if (&now.repo, &now.path) != (&yes.repo, &yes.path) {
        return Ok(());
    }
    let mut moved = vec![ticket.clone()];
    moved.extend(on_below(dirs, ws, &index, &ticket.id)?);
    let added = covering(&top, &moved);
    if added.is_empty() {
        return Ok(());
    }
    let id = top.to_string();
    let _lock = ws.lock(LOCK_TIMEOUT)?;
    let kept = TicketPrefs::load(dirs)
        .agent_ready(ws, &id)
        .and_then(|value| Grant::deserialize(value).ok());
    let Some(mut grant) = kept.filter(|kept| *kept == yes) else {
        return Ok(());
    };
    grant.covers.extend(added);
    record(dirs, ws, &id, Some(&grant))
}

/// The repository and the approval of a Ticket, for a view.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GhostState {
    /// The `repo` that counts and the Ticket that names it.
    pub repo: Option<(String, TicketId)>,
    /// [`is_agent_ready`].
    pub allowed: bool,
    pub by: Option<TicketId>,
}

/// [`GhostState`] of `ticket`. A repository that cannot be read counts as none, and allows
/// nothing.
pub fn ghost_state(dirs: &Dirs, ws: &Workspace, ticket: &Ticket) -> GhostState {
    let Ok(repo) = effective_repo(dirs, ws, ticket) else {
        return GhostState::default();
    };
    let by = Settings::load_from(dirs)
        .ok()
        .and_then(|s| allowing(dirs, ws, ticket, &s.repos));
    GhostState {
        repo,
        allowed: by.is_some(),
        by,
    }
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

fn lift(dirs: &Dirs, ws: &Workspace, ticket: &Ticket) -> Result<bool> {
    let id = ticket.id.to_string();
    release(dirs, ws, &synced(dirs, ws)?, ticket)?;
    {
        let _lock = ws.lock(LOCK_TIMEOUT)?;
        let mut prefs = TicketPrefs::load(dirs);
        if !prefs
            .ghost_off(ws)
            .iter()
            .any(|o| o.eq_ignore_ascii_case(&id))
        {
            return Ok(false);
        }
        prefs.set_ghost_off(ws, &id, false);
        prefs.save(dirs)?;
    }
    cover_moved(dirs, ws, ticket)?;
    Ok(true)
}

fn switch_off(dirs: &Dirs, ws: &Workspace, ticket: &Ticket) -> Result<()> {
    let id = ticket.id.to_string();
    if !is_below_a_yes(dirs, ws, ticket)? {
        return revoke_agent_ready(dirs, ws, &id);
    }
    let index = synced(dirs, ws)?;
    let mut gone = BTreeSet::from([id.clone()]);
    gone.extend(below(&index, &ticket.id)?.iter().map(|t| t.id.to_string()));
    let _lock = ws.lock(LOCK_TIMEOUT)?;
    let mut prefs = TicketPrefs::load(dirs);
    prefs.set_ghost_off(ws, &id, true);
    prefs.set_agent_ready(ws, &id, None);
    for parent in above(&index, ticket) {
        let key = parent.id.to_string();
        let kept = prefs
            .agent_ready(ws, &key)
            .and_then(|value| Grant::deserialize(value).ok());
        if let Some(mut grant) = kept {
            grant.covers.retain(|covered, _| !gone.contains(covered));
            prefs.set_agent_ready(ws, &key, Some(json!(grant)));
        }
    }
    prefs.save(dirs)
}

pub fn switch_agent_ready(dirs: &Dirs, ws: &Workspace, ticket: &Ticket, on: bool) -> Result<()> {
    if !on {
        return switch_off(dirs, ws, ticket);
    }
    if lift(dirs, ws, ticket)? && is_agent_ready(dirs, ws, ticket) {
        return Ok(());
    }
    allow_agent_ready(dirs, ws, ticket)
}

/// Records the user's yes. Call only for something the user did.
pub fn allow_agent_ready(dirs: &Dirs, ws: &Workspace, ticket: &Ticket) -> Result<()> {
    lift(dirs, ws, ticket)?;
    let mut grant = grant_now(dirs, ws, ticket)?;
    let index = synced(dirs, ws)?;
    grant.covers = covering(&ticket.id, &on_below(dirs, ws, &index, &ticket.id)?);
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
    forget_moved(dirs, ws)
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
    let mut now = grant_now(dirs, ws, &ticket)?;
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
    lift(dirs, ws, &ticket)?;
    now.covers = covering(&ticket.id, &on_below(dirs, ws, &index, &ticket.id)?);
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

    fn labelled(ws: &Workspace) -> Ticket {
        create_ticket_with(ws, "top", None, |t| {
            t.labels = vec![AGENT_READY_LABEL.into()]
        })
        .unwrap()
    }

    fn by(dirs: &Dirs, ws: &Workspace, t: &Ticket) -> Option<String> {
        let mut index = Index::open(ws, dirs).unwrap();
        index.sync().unwrap();
        let repos = Settings::load_from(dirs).unwrap().repos;
        allowed_by(dirs, ws, &index, t, &repos).map(|id| id.to_string())
    }

    fn set_parent(ws: &Workspace, t: &Ticket, parent: &Ticket) -> Ticket {
        edit_ticket(ws, &file(ws, t), |t| {
            t.parent = Some(parent.id.clone());
            Ok(())
        })
        .unwrap()
    }

    #[test]
    fn a_yes_on_a_parent_covers_child_and_grandchild_also_added_later() {
        let (_t, ws, dirs) = env();
        let top = labelled(&ws);
        allow_agent_ready(&dirs, &ws, &top).unwrap();
        let child = create_ticket(&ws, "child", Some(&top.id)).unwrap();
        let grandchild = create_ticket(&ws, "grandchild", Some(&child.id)).unwrap();
        assert_eq!(by(&dirs, &ws, &child).as_deref(), Some("kiln-1"));
        assert_eq!(by(&dirs, &ws, &grandchild).as_deref(), Some("kiln-1"));
        assert_eq!(by(&dirs, &ws, &top).as_deref(), Some("kiln-1"));
        assert!(is_agent_ready(&dirs, &ws, &grandchild));
        let state = ghost_state(&dirs, &ws, &grandchild);
        assert!(state.allowed);
        assert_eq!(state.by, Some(top.id.clone()));
    }

    #[test]
    fn a_new_yes_covers_tickets_that_were_already_below() {
        let (_t, ws, dirs) = env();
        let top = labelled(&ws);
        let early = create_ticket(&ws, "early", None).unwrap();
        let early = set_parent(&ws, &early, &top);
        let own_child = create_ticket(&ws, "of early", Some(&early.id)).unwrap();
        allow_agent_ready(&dirs, &ws, &top).unwrap();
        assert_eq!(by(&dirs, &ws, &early).as_deref(), Some("kiln-1"));
        assert_eq!(by(&dirs, &ws, &own_child).as_deref(), Some("kiln-1"));
        let late = create_ticket(&ws, "late", None).unwrap();
        let late = set_parent(&ws, &late, &top);
        assert_eq!(by(&dirs, &ws, &late), None);
        assert!(!is_agent_ready(&dirs, &ws, &late));
        cover_moved(&dirs, &ws, &late).unwrap();
        assert_eq!(by(&dirs, &ws, &late).as_deref(), Some("kiln-1"));
    }

    #[test]
    fn a_ticket_added_below_a_moved_in_one_is_covered_only_with_the_users_move() {
        let (_t, ws, dirs) = env();
        let top = labelled(&ws);
        allow_agent_ready(&dirs, &ws, &top).unwrap();
        let moved = create_ticket(&ws, "moved", None).unwrap();
        let moved = set_parent(&ws, &moved, &top);
        let added = create_ticket(&ws, "added", Some(&moved.id)).unwrap();
        assert_eq!(by(&dirs, &ws, &added), None, "an agent's move");
        cover_moved(&dirs, &ws, &moved).unwrap();
        let later = create_ticket(&ws, "later", Some(&moved.id)).unwrap();
        let deeper = create_ticket(&ws, "deeper", Some(&later.id)).unwrap();
        for t in [&added, &later, &deeper] {
            assert_eq!(by(&dirs, &ws, t).as_deref(), Some("kiln-1"), "{}", t.id);
        }
        let loose = create_ticket(&ws, "loose", None).unwrap();
        let loose = set_parent(&ws, &loose, &moved);
        assert_eq!(by(&dirs, &ws, &loose), None);
    }

    #[test]
    fn a_ticket_moved_out_loses_its_cover_but_not_its_exception() {
        let (_t, ws, dirs) = env();
        let top = labelled(&ws);
        allow_agent_ready(&dirs, &ws, &top).unwrap();
        let inner = create_ticket(&ws, "inner", Some(&top.id)).unwrap();
        let other = create_ticket(&ws, "other", None).unwrap();
        let moved = create_ticket(&ws, "moved", None).unwrap();
        let child = create_ticket(&ws, "child", None).unwrap();
        let child = set_parent(&ws, &child, &moved);
        let moved = set_parent(&ws, &moved, &top);
        cover_moved(&dirs, &ws, &moved).unwrap();

        let within = set_parent(&ws, &moved, &inner);
        forget_moved(&dirs, &ws).unwrap();
        assert!(is_agent_ready(&dirs, &ws, &within), "still below");
        assert!(is_agent_ready(&dirs, &ws, &child));

        let out = set_parent(&ws, &within, &other);
        forget_moved(&dirs, &ws).unwrap();
        let back = set_parent(&ws, &out, &top);
        assert!(!is_agent_ready(&dirs, &ws, &back));
        assert!(!is_agent_ready(&dirs, &ws, &child));

        switch_agent_ready(&dirs, &ws, &inner, false).unwrap();
        let away = set_parent(&ws, &inner, &other);
        forget_moved(&dirs, &ws).unwrap();
        let again = set_parent(&ws, &away, &top);
        assert!(!is_agent_ready(&dirs, &ws, &again));
    }

    #[test]
    fn a_move_by_file_that_the_apps_sync_sees_takes_the_cover() {
        let (_t, ws, dirs) = env();
        let top = labelled(&ws);
        allow_agent_ready(&dirs, &ws, &top).unwrap();
        let moved = create_ticket(&ws, "moved", None).unwrap();
        let moved = set_parent(&ws, &moved, &top);
        cover_moved(&dirs, &ws, &moved).unwrap();
        let out = edit_ticket(&ws, &file(&ws, &moved), |t| {
            t.parent = None;
            Ok(())
        })
        .unwrap();
        let mut index = Index::open(&ws, &dirs).unwrap();
        index.sync().unwrap();
        forget_unlabelled(&dirs, &ws, &index.list(&Default::default()).unwrap()).unwrap();
        let back = set_parent(&ws, &out, &top);
        assert!(!is_agent_ready(&dirs, &ws, &back));
    }

    #[test]
    fn a_cards_yes_covers_the_tickets_already_below() {
        let (_t, ws, dirs) = env();
        let top = create_ticket(&ws, "top", None).unwrap();
        let early = create_ticket(&ws, "early", None).unwrap();
        let early = set_parent(&ws, &early, &top);
        let card = request_agent_ready(&dirs, &ws, &top, None).unwrap();
        answer_agent_ready(&ws, &dirs, &card, AGENT_READY_YES, false).unwrap();
        assert_eq!(by(&dirs, &ws, &early).as_deref(), Some("kiln-1"));
    }

    #[test]
    fn a_ticket_below_with_another_repository_is_not_covered() {
        let (tmp, ws, dirs) = env();
        let mut s = Settings::load_from(&dirs).unwrap();
        s.repos = ["web", "api"]
            .map(|name| Repo {
                name: name.into(),
                path: tmp.path().join(name),
                ..Repo::default()
            })
            .to_vec();
        s.save_to(&dirs).unwrap();
        let top = labelled(&ws);
        let top = set_repo(&ws, &top, "web");
        allow_agent_ready(&dirs, &ws, &top).unwrap();
        let child = create_ticket(&ws, "child", Some(&top.id)).unwrap();
        assert_eq!(by(&dirs, &ws, &child).as_deref(), Some("kiln-1"));
        let child = set_repo(&ws, &child, "api");
        assert_eq!(by(&dirs, &ws, &child), None);
        assert!(!is_agent_ready(&dirs, &ws, &child));
        let other = create_ticket(&ws, "other", None).unwrap();
        let other = set_repo(&ws, &other, "api");
        let other = set_parent(&ws, &other, &top);
        cover_moved(&dirs, &ws, &other).unwrap();
        let other = set_repo(&ws, &other, "web");
        assert_eq!(by(&dirs, &ws, &other), None, "not recorded by the move");
    }

    fn off_tree(ws: &Workspace, dirs: &Dirs) -> [Ticket; 4] {
        let top = labelled(ws);
        allow_agent_ready(dirs, ws, &top).unwrap();
        let middle = create_ticket(ws, "middle", Some(&top.id)).unwrap();
        let leaf = create_ticket(ws, "leaf", Some(&middle.id)).unwrap();
        let sibling = create_ticket(ws, "sibling", Some(&top.id)).unwrap();
        switch_agent_ready(dirs, ws, &middle, false).unwrap();
        [top, middle, leaf, sibling]
    }

    #[test]
    fn a_sub_ticket_switched_off_keeps_its_tree_away_until_it_is_switched_on() {
        let (_t, ws, dirs) = env();
        let [top, middle, leaf, sibling] = off_tree(&ws, &dirs);
        let later = create_ticket(&ws, "later", Some(&middle.id)).unwrap();
        for t in [&middle, &leaf, &later] {
            assert_eq!(by(&dirs, &ws, t), None, "{}", t.id);
            assert!(!is_agent_ready(&dirs, &ws, t), "{}", t.id);
            assert!(!ghost_state(&dirs, &ws, t).allowed, "{}", t.id);
        }
        for t in [&top, &sibling] {
            assert_eq!(by(&dirs, &ws, t).as_deref(), Some("kiln-1"), "{}", t.id);
        }
        let mut index = Index::open(&ws, &dirs).unwrap();
        index.rebuild().unwrap();
        drop(index);
        std::fs::remove_file(crate::index::index_path(&ws, &dirs)).unwrap();
        assert!(!is_agent_ready(&dirs, &ws, &leaf));
        allow_agent_ready(&dirs, &ws, &top).unwrap();
        assert!(
            !is_agent_ready(&dirs, &ws, &leaf),
            "a new yes on the parent"
        );

        let mut middle = middle.clone();
        middle.labels = vec![AGENT_READY_LABEL.into()];
        middle.save(&file(&ws, &middle)).unwrap();
        switch_agent_ready(&dirs, &ws, &middle, true).unwrap();
        for t in [&middle, &leaf, &later] {
            assert_eq!(by(&dirs, &ws, t).as_deref(), Some("kiln-1"), "{}", t.id);
        }
    }

    #[test]
    fn only_the_users_yes_lifts_a_switched_off_sub_ticket() {
        let (_t, ws, dirs) = env();
        let [top, middle, leaf, _] = off_tree(&ws, &dirs);
        let away = create_ticket(&ws, "away", None).unwrap();
        let away = set_parent(&ws, &away, &top);
        let moved = set_parent(&ws, &middle, &away);
        assert!(!is_agent_ready(&dirs, &ws, &moved));
        let back = set_parent(&ws, &moved, &top);
        assert!(!is_agent_ready(&dirs, &ws, &back));
        cover_moved(&dirs, &ws, &back).unwrap();
        assert!(!is_agent_ready(&dirs, &ws, &back), "a move is no switch");
        let out = set_parent(&ws, &leaf, &top);
        assert!(!is_agent_ready(&dirs, &ws, &out), "moved out by the file");
        revoke_agent_ready(&dirs, &ws, &back.id.to_string()).unwrap();
        assert!(!is_agent_ready(&dirs, &ws, &back));

        let card = request_agent_ready(&dirs, &ws, &back, None).unwrap();
        answer_agent_ready(&ws, &dirs, &card, AGENT_READY_YES, true).unwrap_err();
        assert!(!is_agent_ready(&dirs, &ws, &back));
        answer_agent_ready(&ws, &dirs, &card, AGENT_READY_YES, false).unwrap();
        let read = Ticket::read(&file(&ws, &back)).unwrap();
        assert!(is_agent_ready(&dirs, &ws, &read));
        assert!(is_agent_ready(&dirs, &ws, &out));
    }

    #[test]
    fn a_ticket_moved_into_a_tree_and_out_of_a_switched_off_part_is_not_covered() {
        let (_t, ws, dirs) = env();
        let top = labelled(&ws);
        let middle = create_ticket(&ws, "middle", Some(&top.id)).unwrap();
        let other = create_ticket(&ws, "other", None).unwrap();
        let other = set_parent(&ws, &other, &middle);
        allow_agent_ready(&dirs, &ws, &top).unwrap();
        assert!(is_agent_ready(&dirs, &ws, &other));
        switch_agent_ready(&dirs, &ws, &middle, false).unwrap();
        assert!(!is_agent_ready(&dirs, &ws, &other));
        let out = set_parent(&ws, &other, &top);
        assert!(!is_agent_ready(&dirs, &ws, &out));
    }

    #[test]
    fn an_old_yes_counts_for_the_tree() {
        let (_t, ws, dirs) = env();
        let top = labelled(&ws);
        let old = json!({"created": format_ts(top.created), "repo": null, "path": null});
        let mut prefs = TicketPrefs::load(&dirs);
        prefs.set_agent_ready(&ws, "kiln-1", Some(old));
        prefs.save(&dirs).unwrap();
        let child = create_ticket(&ws, "child", Some(&top.id)).unwrap();
        assert_eq!(by(&dirs, &ws, &child).as_deref(), Some("kiln-1"));
        revoke_agent_ready(&dirs, &ws, "kiln-1").unwrap();
        assert_eq!(by(&dirs, &ws, &child), None);
    }
}
