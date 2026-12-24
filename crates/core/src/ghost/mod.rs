//! Ghosts (ADR-0021): agent Sessions without a terminal. This module says what a Ghost is given
//! (its worktree, task, settings, skill and MCP servers) and which cards Kiln raises for it;
//! [`run`] runs one step. Call everything here off the UI thread.

pub mod run;

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::accounts;
use crate::cards::{Card, CardKind, CardOption, CardStore, DECISION_META, DECLINE, OTHER};
use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::git::worktree::{Worktree, Worktrees, ghost_branch};
use crate::index::Index;
use crate::session::{SessionId, agent_settings_json, workspace_key_of};
use crate::settings::{Repo, Settings, write_atomic};
use crate::ticket::{Ticket, is_agent_ready_with, resolve_repo};
use crate::workspace::Workspace;

/// `meta.type` of the card that asks whether a Ghost may run what auto mode refused.
pub const PERMISSION_META: &str = "ghost_permission";
/// `meta.type` of the card that says a Ghost cannot go on by itself.
pub const STUCK_META: &str = "ghost_stuck";
pub const YES: &str = "yes";
pub const NO: &str = "no";

const SKILL: &str = include_str!("../../kit/skills/ghost/SKILL.md");
/// Files at the root of a repository that hold its rules.
const RULE_FILES: [&str; 3] = ["CLAUDE.md", "AGENTS.md", "CONTRIBUTING.md"];

/// Whether `card` asks for a permission only the user may give.
pub fn is_permission_request(card: &Card) -> bool {
    card.meta["type"] == PERMISSION_META
}

/// What a Ghost starts from.
#[derive(Debug, Clone)]
pub struct Work {
    pub ticket: String,
    /// The `[[repos]]` entry, or one made from the path the Ticket names.
    pub repo: Repo,
    pub worktree: Worktree,
    /// The account id of the repository's folder; `None` is the first account.
    pub account: Option<String>,
    /// The prompt of the first step, without the skill command.
    pub task: String,
}

fn same_folder(a: &Path, b: &Path) -> bool {
    let full = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    a == b || full(a) == full(b)
}

/// The account last used in `folder`, if Settings still has it.
pub fn account_for(settings: &Settings, folder: &Path) -> Option<String> {
    settings
        .folder_accounts
        .iter()
        .find(|(path, _)| same_folder(Path::new(path), folder))
        .map(|(_, id)| id.clone())
        .filter(|id| settings.accounts.iter().any(|a| &a.id == id))
}

/// The default branch of the remote, else what is checked out.
fn default_base(repo: &Path) -> String {
    let args = ["rev-parse", "--verify", "--quiet", "origin/HEAD"];
    match crate::git::git(repo, args, &[], crate::git::SHORT) {
        Ok(_) => "origin/HEAD".to_owned(),
        Err(_) => "HEAD".to_owned(),
    }
}

/// The task text of the first step: the Ticket, its parent's goal, where the repository's rules
/// are and what is expected.
pub fn task_text(ticket: &Ticket, parent: Option<&Ticket>, rules: &[&str], branch: &str) -> String {
    let mut out = format!(
        "Ticket {}: {}\n\n{}\n",
        ticket.id,
        ticket.title,
        ticket.body().trim()
    );
    if let Some(p) = parent {
        let goal = p
            .body()
            .split("\n\n")
            .map(str::trim)
            .find(|s| !s.is_empty() && !s.starts_with('#'))
            .unwrap_or_default();
        out.push_str(&format!("\nParent {}: {}\n{goal}\n", p.id, p.title));
    }
    if !rules.is_empty() {
        out.push_str(&format!("\nRepository rules: {}\n", rules.join(", ")));
    }
    out.push_str(&format!(
        "Branch: {branch}\nExpected: the change committed on this branch, then the JSON object.\n"
    ));
    out
}

/// The worktree and task for the Ticket `id`. Refuses a Ticket the user has not allowed for
/// Ghosts. `base` is what a new branch starts from; `None` is the default branch.
pub fn prepare_work(
    ws: &Workspace,
    dirs: &Dirs,
    settings: &Settings,
    id: &str,
    base: Option<&str>,
) -> Result<Work> {
    let mut index = Index::open(ws, dirs)?;
    index.sync()?;
    let found = index.resolve(id)?;
    let ticket = Ticket::read(&found.path)?;
    if !is_agent_ready_with(dirs, ws, &ticket, &settings.repos) {
        return Err(Error::Session(format!(
            "{} is not allowed for Ghosts",
            ticket.id
        )));
    }
    let (value, _) = index
        .repo_of(&ticket.id)?
        .ok_or_else(|| Error::Session(format!("{} names no repository", ticket.id)))?;
    let found = resolve_repo(&settings.repos, &value).map_err(Error::Session)?;
    let repo = settings
        .repos
        .iter()
        .find(|r| r.path == found.path)
        .cloned()
        .unwrap_or_else(|| Repo {
            path: found.path.clone(),
            ..Repo::default()
        });
    let parent = match &ticket.parent {
        Some(p) => Some(Ticket::read(&index.resolve(&p.to_string())?.path)?),
        None => None,
    };
    let base = base.map_or_else(|| default_base(&found.path), str::to_owned);
    let ticket_id = ticket.id.to_string();
    let branch = ghost_branch(&ticket_id, &ticket.title);
    let worktree =
        Worktrees::new(dirs).add(&found.path, &found.name, &ticket_id, &branch, &base)?;
    let rules: Vec<&str> = RULE_FILES
        .into_iter()
        .filter(|f| worktree.path.join(f).is_file())
        .collect();
    let task = task_text(&ticket, parent.as_ref(), &rules, &branch);
    Ok(Work {
        ticket: ticket_id,
        account: account_for(settings, &repo.path)
            .or_else(|| account_for(settings, &worktree.repo)),
        repo,
        worktree,
        task,
    })
}

/// The first account: the given one, else the one of Kiln's environment.
fn first_account(first: Option<&accounts::First>) -> Result<accounts::First> {
    first
        .cloned()
        .or_else(|| accounts::First::from_env(|k| std::env::var_os(k)))
        .ok_or(Error::NoHomeDir)
}

fn parse_json(text: &str) -> Option<Value> {
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

fn read_json(path: &Path) -> Value {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| parse_json(&t))
        .unwrap_or(Value::Null)
}

/// The user's `settings.json`. Only a missing file is empty: what cannot be read may hold `deny`
/// rules, so it is an error.
fn user_settings(path: &Path) -> Result<Value> {
    let why = |e: &str| Error::Session(format!("cannot read {}: {e}", path.display()));
    match std::fs::read_to_string(path) {
        Ok(text) => parse_json(&text)
            .filter(Value::is_object)
            .ok_or_else(|| why("it is not a JSON object")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Null),
        Err(e) => Err(why(&e.to_string())),
    }
}

/// Where the `--settings` file of the Session `id` is while its step runs.
pub(crate) fn settings_file(dirs: &Dirs, id: &SessionId) -> PathBuf {
    dirs.agent_dir().join(format!("ghost-settings-{id}.json"))
}

/// What the `--settings` file of a Ghost holds, and the login variables of the user's `env`,
/// which go to the process and never to disk (ADR-0019). The file has Kiln's hooks and, because a
/// Ghost does not load the user's settings source, the user's `permissions.deny` and
/// `permissions.ask`, `autoMode`, `sandbox`, `env` and `apiKeyHelper`.
pub(crate) fn settings_json(
    hook: &Path,
    account_folder: Option<&Path>,
    first: Option<&accounts::First>,
) -> Result<(String, Vec<(String, String)>)> {
    let folder = match account_folder {
        Some(f) => f.to_path_buf(),
        None => first_account(first)?.dir,
    };
    let mut user = user_settings(&folder.join("settings.json"))?;
    let mut login = Vec::new();
    if let Some(env) = user.get_mut("env").and_then(Value::as_object_mut) {
        env.retain(|name, value| {
            let is_login = accounts::LOGIN_ENV
                .iter()
                .any(|l| name.eq_ignore_ascii_case(l));
            if is_login {
                let value = value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_owned);
                login.push((name.clone(), value));
            }
            !is_login
        });
    }
    let mut doc: Value =
        serde_json::from_str(&agent_settings_json(hook, &Map::new())).unwrap_or_else(|_| json!({}));
    if let Some(doc) = doc.as_object_mut() {
        doc.remove("statusLine");
        for key in ["autoMode", "sandbox", "env", "apiKeyHelper"] {
            if let Some(v) = user.get(key) {
                doc.insert(key.to_owned(), v.clone());
            }
        }
        let permissions: Map<String, Value> = ["deny", "ask"]
            .into_iter()
            .filter_map(|k| Some((k.to_owned(), user["permissions"].get(k)?.clone())))
            .collect();
        if !permissions.is_empty() {
            doc.insert("permissions".to_owned(), Value::Object(permissions));
        }
    }
    Ok((format!("{doc:#}\n"), login))
}

/// Writes the rules of the `ghost` skill, which every step appends to the system prompt, and
/// returns the file. The task is not part of them: a skill's arguments are substituted into text
/// whose `` !`command` `` spans Claude Code runs.
pub(crate) fn write_rules(dirs: &Dirs) -> Result<PathBuf> {
    let body = SKILL.splitn(3, "---").nth(2).unwrap_or(SKILL).trim_start();
    let file = dirs.data_dir().join("ghost-rules.md");
    if std::fs::read_to_string(&file).ok().as_deref() != Some(body) {
        write_atomic(&file, body.as_bytes())?;
    }
    Ok(file)
}

/// `.mcp.json` as committed where the worktree's branch started. The file in the worktree does not
/// count: a Ghost can write it, and a later step would run the command it names.
fn committed_mcp(dirs: &Dirs, worktree: &Path) -> Result<Value> {
    let known = Worktrees::new(dirs)
        .list()?
        .into_iter()
        .find(|w| same_folder(&w.path, worktree));
    let Some(known) = known else {
        return Ok(Value::Null);
    };
    let args = ["show".to_owned(), format!("{}:.mcp.json", known.base)];
    let text = crate::git::git(&known.repo, args, &[], crate::git::SHORT).ok();
    Ok(text
        .and_then(|t| parse_json(&String::from_utf8_lossy(&t)))
        .unwrap_or(Value::Null))
}

/// The `--mcp-config` file with the servers the repository's settings name, taken as Claude Code
/// ranks them: the account's own for this repository, the committed `.mcp.json`, the account's own
/// for every folder. `None` when the settings name none.
pub(crate) fn mcp_config(
    dirs: &Dirs,
    id: &SessionId,
    repo: &Repo,
    worktree: &Path,
    account_folder: Option<&Path>,
    first: Option<&accounts::First>,
) -> Result<Option<PathBuf>> {
    if repo.mcp_servers.is_empty() {
        return Ok(None);
    }
    let json_path = match account_folder {
        Some(f) => f.join(".claude.json"),
        None => first_account(first)?.json,
    };
    let account = read_json(&json_path);
    let local = account["projects"]
        .as_object()
        .into_iter()
        .flatten()
        .find(|(path, _)| same_folder(Path::new(path), &repo.path))
        .map_or(Value::Null, |(_, project)| project.clone());
    let sources = [local, committed_mcp(dirs, worktree)?, account];
    let mut servers = Map::new();
    for name in &repo.mcp_servers {
        let found = sources
            .iter()
            .find_map(|s| s["mcpServers"].get(name))
            .ok_or_else(|| Error::Session(format!("no MCP server named {name:?}")))?;
        servers.insert(name.clone(), found.clone());
    }
    let text = format!("{:#}\n", json!({ "mcpServers": servers }));
    let file = dirs.agent_dir().join(format!("ghost-mcp-{id}.json"));
    write_atomic(&file, text.as_bytes())?;
    Ok(Some(file))
}

fn option(key: &str, label: &str, effect: &str) -> CardOption {
    CardOption {
        key: key.into(),
        label: label.into(),
        effect: Some(effect.into()),
        ..CardOption::default()
    }
}

/// Raises an urgent card of the Ghost's Session and returns its id.
fn raise(
    ws: &Workspace,
    dirs: &Dirs,
    (session, ticket): (&SessionId, &str),
    title: String,
    body: String,
    meta: Value,
    options: Vec<CardOption>,
) -> Result<String> {
    let mut card = Card::new(CardKind::Decision, title, workspace_key_of(ws));
    card.session = Some(session.clone());
    card.ticket = Some(ticket.to_owned());
    card.body_md = body;
    card.urgent = true;
    card.meta = meta;
    card.options = options;
    CardStore::new(dirs.cards_file()).append_created(&card)?;
    Ok(card.id)
}

/// What the user's answer to `card` says to the Ghost: the prompt of the resumed step and the
/// permission rules that step gets. `None` while the card is open, and for an answer that ends
/// the work.
pub fn answer_prompt(card: &Card) -> Option<(String, Vec<String>)> {
    let answer = card.resolved.as_ref()?;
    let key = answer.option_key.as_str();
    let note = answer
        .text
        .as_deref()
        .map(|t| format!(" {t}"))
        .unwrap_or_default();
    let list = |k: &str| -> Vec<String> {
        card.meta[k]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect()
    };
    match card.meta["type"].as_str()? {
        PERMISSION_META if key == YES => Some((
            format!(
                "The user allows this for this run: {}. Go on.",
                list("asked").join("; ")
            ),
            list("allow"),
        )),
        PERMISSION_META => Some((
            format!(
                "The user does not allow this: {}. Go on without it, or end with done false.",
                list("asked").join("; ")
            ),
            Vec::new(),
        )),
        STUCK_META if key == YES => Some(("Try again.".to_owned(), Vec::new())),
        DECISION_META if key != DECLINE => {
            let chosen = card
                .options
                .iter()
                .find(|o| o.key == key)
                .map_or("", |o| o.label.as_str());
            let chosen = if key == OTHER { "" } else { chosen };
            Some((
                format!("Your card {:?} was answered: {chosen}{note}", card.title),
                Vec::new(),
            ))
        }
        DECISION_META => Some((
            format!(
                "The user will not decide {:?}.{note} Go on without it, or end with done false.",
                card.title
            ),
            Vec::new(),
        )),
        _ => None,
    }
}
