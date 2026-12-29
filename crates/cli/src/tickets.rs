//! Ticket commands: create, list, ready, show, update, comment, close (schema: docs/CLI.md).

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Args, Subcommand};
use kiln_core::index::{Index, IndexedTicket, ListQuery};
use kiln_core::session::SessionId;
use kiln_core::ticket::{
    Priority, State, Ticket, TicketId, allow_agent_ready, cover_moved, create_ticket_with,
    edit_ticket, forget_moved, ghost_state, hold_taken, is_agent_ready, is_agent_ready_label,
    is_below_a_yes, is_switched_off, now_utc, request_agent_ready, resolve_repo,
    revoke_agent_ready, set_criterion,
};
use kiln_core::{Dirs, Error, Settings, Workspace};
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// An opened Workspace with an up-to-date index.
pub struct Session {
    pub dirs: Dirs,
    pub ws: Workspace,
    pub index: Index,
    pub settings: Settings,
}

impl Session {
    pub fn open(flag: Option<PathBuf>, dirs: &Dirs) -> Result<Self> {
        let settings = Settings::load_from(dirs)?;
        let ws = resolve_workspace(flag, &settings)?;
        let mut index = Index::open(&ws, dirs)?;
        index.sync()?;
        Ok(Self {
            dirs: dirs.clone(),
            ws,
            index,
            settings,
        })
    }

    fn resolve(&self, text: &str) -> Result<IndexedTicket> {
        Ok(self.index.resolve(text)?)
    }

    fn resolve_id(&self, text: &str) -> Result<TicketId> {
        Ok(self.resolve(text)?.id)
    }
}

/// `--workspace`, else `KILN_WORKSPACE`, else the nearest folder above the cwd with `.kiln/`,
/// else the Workspace path in Settings.
pub fn resolve_workspace(flag: Option<PathBuf>, settings: &Settings) -> Result<Workspace> {
    if let Some(path) = flag {
        return Ok(Workspace::open(path)?);
    }
    if let Some(path) = std::env::var_os("KILN_WORKSPACE").filter(|v| !v.is_empty()) {
        return Ok(Workspace::open(PathBuf::from(path))?);
    }
    if let Ok(cwd) = std::env::current_dir()
        && let Some(root) = cwd.ancestors().find(|a| Workspace::has_marker(a))
    {
        return Ok(Workspace::open(root)?);
    }
    match &settings.workspace_path {
        Some(path) => Ok(Workspace::open(path)?),
        None => bail!(
            "no Workspace found: pass --workspace, set KILN_WORKSPACE, run inside a Workspace, \
             or set workspace_path in Settings"
        ),
    }
}

fn parse_state(text: &str) -> Result<State> {
    let key: String = text
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '_'))
        .collect::<String>()
        .to_ascii_lowercase();
    match key.as_str() {
        "notstarted" => Ok(State::NotStarted),
        "inprogress" => Ok(State::InProgress),
        "done" => Ok(State::Done),
        _ => bail!("unknown state {text:?}: use not-started, in-progress or done"),
    }
}

fn parse_priority(text: &str) -> Result<Priority> {
    Priority::parse(&text.to_ascii_lowercase())
        .with_context(|| format!("unknown priority {text:?}: use urgent, high, medium or low"))
}

pub fn stamp(t: OffsetDateTime) -> Result<String> {
    Ok(t.to_offset(time::UtcOffset::UTC).format(&Rfc3339)?)
}

pub fn opt_stamp(t: Option<OffsetDateTime>) -> Result<Value> {
    Ok(match t {
        Some(t) => Value::String(stamp(t)?),
        None => Value::Null,
    })
}

/// The `repo` that counts for a Ticket: its value and the Ticket that names it. A parent that
/// cannot be read gives none.
fn repo_of(s: &Session, t: &IndexedTicket) -> Option<(String, TicketId)> {
    s.index.repo_of(&t.id).ok().flatten()
}

/// The Session this command runs in (`KILN_SESSION`); `None` when the user runs it.
fn agent_session() -> Option<String> {
    std::env::var_os("KILN_SESSION")
        .filter(|v| !v.is_empty())
        .map(|v| v.to_string_lossy().into_owned())
}

/// `agent-ready` asked for from a Session: the user is asked instead (ADR-0020).
fn ask_agent_ready(s: &Session, ticket: &Ticket, session: &str) -> Result<()> {
    if is_agent_ready(&s.dirs, &s.ws, ticket) {
        return Ok(());
    }
    let session = SessionId::parse(session).ok();
    let card = request_agent_ready(&s.dirs, &s.ws, ticket, session)?;
    eprintln!(
        "agent-ready is the user's to set: card {} asks \"{}\"",
        card.id, card.title
    );
    Ok(())
}

/// Summary object shared by `list`, `ready` and (as a base) `show`.
pub fn summary_json(t: &IndexedTicket) -> Result<Value> {
    Ok(json!({
        "id": t.id.to_string(),
        "title": t.title,
        "state": t.state.as_str(),
        "priority": t.priority.map(Priority::as_str),
        "labels": t.labels,
        "parent": t.parent.as_ref().map(ToString::to_string),
        "created": stamp(t.created)?,
        "updated": stamp(t.updated)?,
        "closed": opt_stamp(t.closed)?,
        "path": t.path,
    }))
}

fn ids_json(list: &[IndexedTicket]) -> Vec<String> {
    list.iter().map(|t| t.id.to_string()).collect()
}

fn show_json(s: &Session, t: &IndexedTicket) -> Result<Value> {
    let file = Ticket::read(&t.path)?;
    let mut v = summary_json(t)?;
    let ready = s.index.ready()?.iter().any(|r| r.id == t.id);
    let comments = file
        .comments
        .iter()
        .map(|c| Ok(json!({"at": stamp(c.at)?, "author": c.author, "text": c.text})))
        .collect::<Result<Vec<Value>>>()?;
    let repo = repo_of(s, t);
    let ghost = ghost_state(&s.dirs, &s.ws, &file);
    let repo_path = repo
        .as_ref()
        .and_then(|(value, _)| resolve_repo(&s.settings.repos, value).ok())
        .map(|r| r.path);
    let extra = json!({
        "repo": repo.as_ref().map(|(value, _)| value),
        "repo_from": repo.as_ref().map(|(_, from)| from.to_string()),
        "repo_path": repo_path,
        "agent_ready": ghost.allowed,
        "allowed_by": ghost.by.as_ref().map(ToString::to_string),
        "blocks": file.blocks.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "blocked_by": ids_json(&s.index.blockers(&t.id)?),
        "children": ids_json(&s.index.children(&t.id)?),
        "discovered_from": file.discovered_from.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "close_reason": file.close_reason,
        "ready": ready,
        "body": file.body(),
        "comments": comments,
    });
    if let (Some(base), Some(extra)) = (v.as_object_mut(), extra.as_object()) {
        base.extend(extra.clone());
    }
    Ok(v)
}

pub fn print_json(v: &Value) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(v)?);
    Ok(())
}

fn line(t: &IndexedTicket) -> String {
    let prio = t.priority.map_or("-", Priority::as_str);
    format!(
        "{:<12} {:<12} {:<7} {}",
        t.id,
        t.state.as_str(),
        prio,
        t.title
    )
}

fn print_list(tickets: &[IndexedTicket], json: bool) -> Result<()> {
    if json {
        let items = tickets
            .iter()
            .map(summary_json)
            .collect::<Result<Vec<_>>>()?;
        return print_json(&json!({ "tickets": items }));
    }
    for t in tickets {
        println!("{}", line(t));
    }
    Ok(())
}

fn print_show(s: &Session, t: &IndexedTicket, json: bool) -> Result<()> {
    if json {
        return print_json(&show_json(s, t)?);
    }
    let file = Ticket::read(&t.path)?;
    println!("{}  {}", t.id, t.title);
    println!("state:    {}", t.state.as_str());
    if let Some(p) = t.priority {
        println!("priority: {}", p.as_str());
    }
    if !t.labels.is_empty() {
        println!("labels:   {}", t.labels.join(", "));
    }
    if let Some(p) = &t.parent {
        println!("parent:   {p}");
    }
    if let Some((value, from)) = repo_of(s, t) {
        let from = if from == t.id {
            String::new()
        } else {
            format!(" (from {from})")
        };
        let unknown = match resolve_repo(&s.settings.repos, &value) {
            Ok(_) => String::new(),
            Err(why) => format!(" ({why})"),
        };
        println!("repo:     {value}{from}{unknown}");
    }
    let labelled = t.labels.iter().any(|l| is_agent_ready_label(l));
    let ghost = match ghost_state(&s.dirs, &s.ws, &file).by {
        Some(by) if by != t.id => Some(format!("allowed by {by}")),
        Some(_) => Some("yes".to_owned()),
        None => labelled.then(|| "not allowed by you".to_owned()),
    };
    if let Some(ghost) = ghost {
        println!("ghost:    {ghost}");
    }
    let list = |label: &str, ids: Vec<String>| {
        if !ids.is_empty() {
            println!("{label:<9} {}", ids.join(", "));
        }
    };
    list(
        "blocks:",
        file.blocks.iter().map(ToString::to_string).collect(),
    );
    list("blocked:", ids_json(&s.index.blockers(&t.id)?));
    list("children:", ids_json(&s.index.children(&t.id)?));
    list(
        "found-in:",
        file.discovered_from
            .iter()
            .map(ToString::to_string)
            .collect(),
    );
    println!("created:  {}", stamp(t.created)?);
    println!("updated:  {}", stamp(t.updated)?);
    if let Some(c) = t.closed {
        println!("closed:   {}", stamp(c)?);
    }
    if let Some(r) = &file.close_reason {
        println!("reason:   {r}");
    }
    let body = file.body().trim_end();
    if !body.is_empty() {
        println!("\n{body}");
    }
    Ok(())
}

#[derive(Args)]
pub struct CreateArgs {
    /// Ticket title (one line).
    title: String,
    #[arg(long)]
    parent: Option<String>,
    /// urgent, high, medium or low.
    #[arg(long)]
    priority: Option<String>,
    #[arg(long = "label")]
    labels: Vec<String>,
    /// Ticket this one blocks (repeatable).
    #[arg(long = "blocks")]
    blocks: Vec<String>,
    #[arg(long)]
    discovered_from: Option<String>,
    #[arg(long)]
    body: Option<String>,
    #[arg(long)]
    json: bool,
}

pub fn create(s: &mut Session, a: CreateArgs) -> Result<()> {
    let parent = a.parent.as_deref().map(|p| s.resolve_id(p)).transpose()?;
    let blocks = a
        .blocks
        .iter()
        .map(|b| s.resolve_id(b))
        .collect::<Result<Vec<_>>>()?;
    let from = a
        .discovered_from
        .as_deref()
        .map(|d| s.resolve_id(d))
        .transpose()?;
    let priority = a.priority.as_deref().map(parse_priority).transpose()?;
    if a.title.contains(['\n', '\r']) || a.title.trim().is_empty() {
        bail!("title must be a single non-empty line");
    }
    let session = agent_session();
    let asked = a.labels.iter().any(|l| is_agent_ready_label(l));
    let ticket = create_ticket_with(&s.ws, a.title.trim(), parent.as_ref(), |t| {
        t.priority = priority;
        for label in a
            .labels
            .iter()
            .filter(|l| !l.trim().is_empty() && (session.is_none() || !is_agent_ready_label(l)))
        {
            if !t.labels.contains(label) {
                t.labels.push(label.clone());
            }
        }
        t.blocks = blocks;
        t.discovered_from = from.into_iter().collect();
        if let Some(body) = &a.body {
            t.set_body(body);
        }
    })?;
    if asked {
        match &session {
            Some(session) => ask_agent_ready(s, &ticket, session)?,
            None => allow_agent_ready(&s.dirs, &s.ws, &ticket)?,
        }
    }
    s.index.sync()?;
    if a.json {
        let t = s.resolve(&ticket.id.to_string())?;
        print_json(&show_json(s, &t)?)
    } else {
        println!("{}", ticket.id);
        Ok(())
    }
}

#[derive(Args)]
pub struct ListArgs {
    #[arg(long)]
    state: Option<String>,
    #[arg(long)]
    label: Option<String>,
    /// Include Done Tickets older than the retention window (Settings, default 30 days).
    #[arg(long)]
    all: bool,
    #[arg(long)]
    json: bool,
}

pub fn list(s: &Session, a: ListArgs) -> Result<()> {
    let q = ListQuery {
        state: a.state.as_deref().map(parse_state).transpose()?,
        label: a.label,
        done_within_days: (!a.all).then_some(s.settings.done_retention_days),
        now: None,
    };
    print_list(&s.index.list(&q)?, a.json)
}

pub fn ready(s: &Session, json: bool) -> Result<()> {
    print_list(&s.index.ready()?, json)
}

pub fn show(s: &Session, id: &str, json: bool) -> Result<()> {
    let t = s.resolve(id)?;
    print_show(s, &t, json)
}

#[derive(Args)]
pub struct UpdateArgs {
    id: String,
    #[arg(long)]
    title: Option<String>,
    /// not-started, in-progress or done.
    #[arg(long)]
    state: Option<String>,
    #[arg(long)]
    priority: Option<String>,
    #[arg(long)]
    add_label: Vec<String>,
    #[arg(long)]
    remove_label: Vec<String>,
    /// Ticket this one now blocks (repeatable).
    #[arg(long)]
    add_blocks: Vec<String>,
    #[arg(long)]
    remove_blocks: Vec<String>,
    /// New parent ID, or `none` to clear.
    #[arg(long)]
    parent: Option<String>,
    #[arg(long)]
    json: bool,
}

/// Resolves `text` against the index, falling back to a literal ID (for removals).
fn lenient_id(s: &Session, text: &str) -> Result<TicketId> {
    match s.index.resolve(text) {
        Ok(t) => Ok(t.id),
        Err(Error::TicketNotFound(_)) => Ok(TicketId::parse(text)?),
        Err(e) => Err(e.into()),
    }
}

pub fn update(s: &mut Session, a: UpdateArgs) -> Result<()> {
    let target = s.resolve(&a.id)?;
    let state = a.state.as_deref().map(parse_state).transpose()?;
    let priority = a.priority.as_deref().map(parse_priority).transpose()?;
    let add_blocks = a
        .add_blocks
        .iter()
        .map(|b| s.resolve_id(b))
        .collect::<Result<Vec<_>>>()?;
    let remove_blocks = a
        .remove_blocks
        .iter()
        .map(|b| lenient_id(s, b))
        .collect::<Result<Vec<_>>>()?;
    let parent = match a.parent.as_deref() {
        None => None,
        Some(p) if p.eq_ignore_ascii_case("none") => Some(None),
        Some(p) => Some(Some(s.resolve_id(p)?)),
    };
    if let Some(title) = &a.title
        && (title.contains(['\n', '\r']) || title.trim().is_empty())
    {
        bail!("title must be a single non-empty line");
    }
    let session = agent_session();
    let asked = a.add_label.iter().any(|l| is_agent_ready_label(l));
    let moves = parent.is_some();
    if moves {
        forget_moved(&s.dirs, &s.ws)?;
    }
    let was_off = moves
        && session.is_some()
        && is_switched_off(&s.dirs, &s.ws, &Ticket::read(&target.path)?)?;
    let edited = edit_ticket(&s.ws, &target.path, |t| {
        if let Some(title) = &a.title {
            t.title = title.trim().to_owned();
        }
        if let Some(state) = state
            && state != t.state
        {
            if state == State::Done {
                t.closed.get_or_insert_with(now_utc);
            } else {
                t.closed = None;
                t.close_reason = None;
            }
            t.state = state;
        }
        if priority.is_some() {
            t.priority = priority;
        }
        for label in &a.add_label {
            if session.is_some() && is_agent_ready_label(label) {
                continue;
            }
            if !t.labels.contains(label) {
                t.labels.push(label.clone());
            }
        }
        t.labels.retain(|l| !a.remove_label.contains(l));
        for id in add_blocks {
            if !t.blocks.contains(&id) {
                t.blocks.push(id);
            }
        }
        t.blocks.retain(|b| !remove_blocks.contains(b));
        if let Some(parent) = parent {
            t.parent = parent;
        }
        Ok(())
    })?;
    let removed = a.remove_label.iter().any(|l| is_agent_ready_label(l));
    if !edited.labels.iter().any(|l| is_agent_ready_label(l)) {
        revoke_agent_ready(&s.dirs, &s.ws, &edited.id.to_string())?;
    }
    if asked && !removed {
        match &session {
            Some(session) => ask_agent_ready(s, &edited, session)?,
            None => allow_agent_ready(&s.dirs, &s.ws, &edited)?,
        }
    }
    if moves && edited.parent != target.parent {
        forget_moved(&s.dirs, &s.ws)?;
        match &session {
            Some(session) => {
                let taken = was_off && !is_switched_off(&s.dirs, &s.ws, &edited)?;
                if taken {
                    hold_taken(&s.dirs, &s.ws, &edited)?;
                }
                if taken || is_below_a_yes(&s.dirs, &s.ws, &edited)? {
                    ask_agent_ready(s, &edited, session)?;
                }
            }
            None => cover_moved(&s.dirs, &s.ws, &edited)?,
        }
    }
    s.index.sync()?;
    let t = s.resolve(&target.id.to_string())?;
    print_after_write(s, &t, a.json)
}

fn print_after_write(s: &Session, t: &IndexedTicket, json: bool) -> Result<()> {
    if json {
        print_json(&show_json(s, t)?)
    } else {
        println!("{}", t.id);
        Ok(())
    }
}

#[derive(Args)]
pub struct CommentArgs {
    id: String,
    /// One line of text.
    text: String,
    #[arg(long, default_value = "user")]
    author: String,
    #[arg(long)]
    json: bool,
}

pub fn comment(s: &mut Session, a: CommentArgs) -> Result<()> {
    let target = s.resolve(&a.id)?;
    edit_ticket(&s.ws, &target.path, |t| {
        t.add_comment(now_utc(), &a.author, &a.text)
    })?;
    s.index.sync()?;
    let t = s.resolve(&target.id.to_string())?;
    print_after_write(s, &t, a.json)
}

#[derive(Args)]
pub struct AcArgs {
    id: String,
    /// The criterion, counted from 1 in file order.
    n: usize,
    /// Untick it instead.
    #[arg(long)]
    undo: bool,
    #[arg(long)]
    json: bool,
}

/// Changes one character of the Ticket file, so the indexed fields stay as they are.
pub fn ac(s: &Session, a: AcArgs) -> Result<()> {
    let target = s.resolve(&a.id)?;
    set_criterion(&s.ws, &target.path, a.n, !a.undo)?;
    print_after_write(s, &target, a.json)
}

#[derive(Args)]
pub struct CloseArgs {
    id: String,
    #[arg(long)]
    reason: String,
    #[arg(long)]
    json: bool,
}

pub fn close(s: &mut Session, a: CloseArgs) -> Result<()> {
    let target = s.resolve(&a.id)?;
    if a.reason.contains(['\n', '\r']) || a.reason.trim().is_empty() {
        bail!("--reason must be a single non-empty line");
    }
    edit_ticket(&s.ws, &target.path, |t| {
        t.state = State::Done;
        t.closed = Some(now_utc());
        t.close_reason = Some(a.reason.trim().to_owned());
        Ok(())
    })?;
    s.index.sync()?;
    let t = s.resolve(&target.id.to_string())?;
    print_after_write(s, &t, a.json)
}

/// Exit code for an error: 2 when a Ticket or Session was not found, else 1.
pub fn exit_code(e: &anyhow::Error) -> u8 {
    match e.downcast_ref::<Error>() {
        Some(Error::TicketNotFound(_) | Error::SessionNotFound(_) | Error::CardNotFound(_)) => 2,
        _ => 1,
    }
}

#[derive(Subcommand)]
pub enum TicketCmd {
    /// Show or change a Ticket's (or External ticket's) preferences.
    Prefs {
        /// Ticket ID (prefix and case allowed) or External ticket ID with a stub.
        id: String,
        /// Raise an Info card with the final message when a Session on it ends.
        #[arg(long, value_parser = ["on", "off"])]
        result_cards: Option<String>,
        #[arg(long)]
        json: bool,
    },
}

/// The ID a preference is stored under: the Ticket's, else an External ticket's.
pub(crate) fn pref_id(s: &Session, text: &str) -> Result<String> {
    match s.index.resolve(text) {
        Ok(t) => Ok(t.id.to_string()),
        Err(Error::TicketNotFound(_)) => match s.index.external(text.trim())? {
            Some(e) => Ok(e.id),
            None => Err(Error::TicketNotFound(text.to_owned()).into()),
        },
        Err(e) => Err(e.into()),
    }
}

pub fn prefs(s: &Session, dirs: &Dirs, cmd: TicketCmd) -> Result<()> {
    let TicketCmd::Prefs {
        id,
        result_cards,
        json,
    } = cmd;
    let id = pref_id(s, &id)?;
    if let Some(v) = result_cards {
        kiln_core::ticket_prefs::set_result_cards(dirs, &s.ws, &id, v == "on")?;
    }
    let on = kiln_core::ticket_prefs::TicketPrefs::load(dirs).result_cards(&s.ws, &id);
    if json {
        return print_json(&json!({"id": id, "result_cards": on}));
    }
    println!("{id}: result cards {}", if on { "on" } else { "off" });
    Ok(())
}
