//! Ghosts (ADR-0021): agent Sessions without a terminal. This module says what a Ghost is given
//! (its worktree, task, settings, skill and MCP servers) and which cards Kiln raises for it;
//! [`run`] runs one step. Call everything here off the UI thread.

pub mod director;
pub mod merge;
pub mod pr;
pub mod queue;
pub mod run;
pub mod stage;
pub mod take;

pub use pr::pr_of;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use yaml_rust2::{Yaml, YamlLoader};

use crate::accounts;
use crate::cards::{Card, CardKind, CardOption, CardStore, DECISION_META, DECLINE, OTHER, PASSED};
use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::git::worktree::{Worktree, Worktrees, ghost_branch};
use crate::index::{Index, workspace_hash};
use crate::session::{SessionId, agent_settings_json, workspace_key_of};
use crate::settings::{Repo, Settings, write_atomic};
use crate::ticket::{Ticket, is_agent_ready_with, resolve_repo};
use crate::workspace::Workspace;
use director::load_state_of;

/// `meta.type` of the card that asks whether a Ghost may run what auto mode refused.
pub const PERMISSION_META: &str = "ghost_permission";
/// `meta.type` of the card that says a Ghost cannot go on by itself.
pub const STUCK_META: &str = "ghost_stuck";
pub(crate) const STOPPED_META: &str = "ghost-stopped";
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

/// What `branch` starts from: the default branch of the remote, else what is checked out. It is
/// fetched when the branch is new, so that merged work is in it.
fn default_base(repo: &Path, branch: &str) -> Result<String> {
    let there = |name: &str| {
        let args = ["rev-parse", "--verify", "--quiet", name];
        crate::git::git(repo, args, &[], crate::git::SHORT).is_ok()
    };
    let origin = ["config", "--get", "remote.origin.url"];
    if !there(&format!("refs/heads/{branch}"))
        && crate::git::git(repo, origin, &[], crate::git::SHORT).is_ok()
    {
        return pr::fetch_branch(repo, &pr::default_branch(repo)?);
    }
    let head = if there("origin/HEAD") {
        "origin/HEAD"
    } else {
        "HEAD"
    };
    Ok(head.to_owned())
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
    prepare_shared(ws, dirs, settings, id, base, None)
}

/// [`prepare_work`] on the branch and in the worktree that the sub-Tickets of `group` share.
pub(crate) fn prepare_shared(
    ws: &Workspace,
    dirs: &Dirs,
    settings: &Settings,
    id: &str,
    base: Option<&str>,
    group: Option<&str>,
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
    let ticket_id = ticket.id.to_string();
    let (key, title) = match (group, &parent) {
        (Some(group), Some(p)) => (group.to_owned(), p.title.clone()),
        _ => (ticket_id.clone(), ticket.title.clone()),
    };
    let trees = Worktrees::new(dirs);
    let held: Vec<PathBuf> = load_state_of(dirs, ws)?
        .1
        .into_iter()
        .map(|r| r.worktree)
        .collect();
    let (path, branch) = trees.place(
        &found.path,
        &found.name,
        &key,
        ghost_branch(&key, &title),
        &workspace_hash(ws)[..8],
        &held,
    )?;
    let base = match base {
        Some(base) => base.to_owned(),
        None => default_base(&found.path, &branch)?,
    };
    let worktree = trees.add_at(path, &found.path, &key, &branch, &base)?;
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

/// What Claude Code loads from the worktree with `--setting-sources project,local`.
const CLAUDE_FILES: [&str; 3] = [
    ".claude/settings.json",
    ".claude/skills",
    ".claude/commands",
];
const CLAUDE_LOCAL: &str = ".claude/settings.local.json";

/// Whether an `env` variable of the user's settings may hold a secret.
fn is_secret(name: &str, value: &str) -> bool {
    let name = name.to_ascii_uppercase();
    let parts = [
        "KEY",
        "TOKEN",
        "SECRET",
        "PASSWORD",
        "PASSWD",
        "CREDENTIAL",
        "HEADER",
        "AUTH",
        "COOKIE",
    ];
    accounts::LOGIN_ENV.contains(&name.as_str())
        || ["_PAT", "_PASS", "_PWD"].iter().any(|s| name.ends_with(s))
        || parts.iter().any(|p| name.contains(p))
        // A URL with a login, as of a proxy.
        || value
            .split_once("://")
            .is_some_and(|(_, rest)| rest.split('/').next().is_some_and(|h| h.contains('@')))
}

/// A `deny` or `ask` rule of the user's settings, as it reads in the step's `--settings` file:
/// there a path starting with one `/` no longer starts at the user's account `folder`.
fn anchored_rule(rule: &str, folder: &Path) -> Result<String> {
    let Some((tool, path)) = rule.split_once("(/").filter(|(tool, path)| {
        matches!(
            *tool,
            "Read" | "Edit" | "Write" | "Glob" | "Grep" | "NotebookEdit"
        ) && !path.starts_with('/')
    }) else {
        return Ok(rule.to_owned());
    };
    let folder = run::path_pattern(folder.to_string_lossy().trim_end_matches(['/', '\\']))
        .ok_or_else(|| {
            Error::Session(format!(
                "cannot copy the rule {rule:?} of settings.json: {} cannot be part of a rule",
                folder.display()
            ))
        })?;
    Ok(format!("{tool}({folder}/{path}"))
}

/// Makes the relative paths of `sandbox.filesystem` absolute: in the user's settings they start
/// at the account `folder`.
fn anchor_sandbox(sandbox: &mut Value, folder: &Path) {
    for key in ["allowWrite", "denyWrite", "denyRead", "allowRead"] {
        let Some(paths) = sandbox
            .get_mut("filesystem")
            .and_then(|f| f.get_mut(key))
            .and_then(Value::as_array_mut)
        else {
            continue;
        };
        for path in paths {
            let Some(text) = path.as_str() else {
                continue;
            };
            if !text.starts_with('~') && !Path::new(text).has_root() && !text.contains(':') {
                let rest = text.strip_prefix("./").unwrap_or(text);
                let full = match rest {
                    "." => folder.to_path_buf(),
                    _ => folder.join(rest),
                };
                *path = Value::String(full.to_string_lossy().into_owned());
            }
        }
    }
}

/// `Edit` rules that keep a step from writing what a later step would load.
fn claude_file_rules(worktree: &Path) -> Vec<String> {
    let absolute = run::path_pattern(&worktree.to_string_lossy());
    let roots = std::iter::once(".".to_owned()).chain(absolute);
    roots
        .flat_map(|root| {
            [
                ".claude/settings.json",
                CLAUDE_LOCAL,
                ".claude/skills/**",
                ".claude/commands/**",
            ]
            .map(|file| format!("Edit({root}/{file})"))
        })
        .collect()
}

/// Kiln's record of the worktree at `path`.
fn known_worktree(dirs: &Dirs, path: &Path) -> Result<Option<Worktree>> {
    Ok(Worktrees::new(dirs)
        .list()?
        .into_iter()
        .find(|w| same_folder(&w.path, path)))
}

/// The files at and under `root`/`name`. `Err` names a link or what cannot be read.
fn files_under(root: &Path, name: &str, out: &mut Vec<String>) -> Result<(), String> {
    let path = root.join(name);
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(name.to_owned()),
    };
    if meta.is_dir() {
        for entry in std::fs::read_dir(&path).map_err(|_| name.to_owned())? {
            let entry = entry.map_err(|_| name.to_owned())?;
            let child = format!("{name}/{}", entry.file_name().to_string_lossy());
            files_under(root, &child, out)?;
        }
    } else if meta.is_file() {
        out.push(name.to_owned());
    } else {
        return Err(name.to_owned());
    }
    Ok(())
}

/// Why no step may run in `worktree`: what Claude Code loads from its `.claude` folder is not what
/// the commit its branch started at holds, so a Ghost may have written it. In a folder Kiln has no
/// record of, none of it may exist. Line endings do not count.
pub(crate) fn claude_files_changed(dirs: &Dirs, worktree: &Path) -> Result<Option<String>> {
    let why = |name: &str, how: &str| {
        Ok(Some(format!(
            "{name} {how}. Claude Code would load it, so Kiln runs no step until the worktree's \
             .claude folder is as committed where the branch started."
        )))
    };
    let link = |name: &str| {
        std::fs::symlink_metadata(worktree.join(name)).is_ok_and(|m| m.file_type().is_symlink())
    };
    if link(".claude") {
        return why(".claude", "is a link");
    }
    if std::fs::symlink_metadata(worktree.join(CLAUDE_LOCAL)).is_ok() {
        return why(CLAUDE_LOCAL, "exists");
    }
    let mut found = Vec::new();
    for name in CLAUDE_FILES {
        if let Err(name) = files_under(worktree, name, &mut found) {
            return why(&name, "is a link or cannot be read");
        }
    }
    let mut committed = BTreeMap::new();
    let known = known_worktree(dirs, worktree)?;
    if let Some(known) = &known {
        // Claude Code also loads `.claude` folders further down, as it reads files there.
        if let Err(name) = nested_claude_files(worktree, &mut found) {
            return why(&name, "is a link or cannot be read");
        }
        committed = tree_entries(&known.repo, &known.base)?;
        // What a step committed or staged counts too, whatever the disk holds now.
        for (place, entries) in [
            ("in HEAD", tree_entries(worktree, "HEAD")?),
            ("in the index", index_entries(worktree)?),
        ] {
            let differs = entries
                .keys()
                .chain(committed.keys())
                .find(|n| entries.get(*n) != committed.get(*n));
            if let Some(name) = differs {
                return why(name, &format!("is {place} not as where the branch started"));
            }
        }
        committed.remove(CLAUDE_LOCAL);
    }
    let found: BTreeSet<String> = found.into_iter().collect();
    if let Some(name) = committed.keys().find(|n| !found.contains(*n)) {
        return why(name, "was removed");
    }
    let plain = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).replace("\r\n", "\n");
    for name in found {
        let (Some(known), Some((_, hash))) = (&known, committed.get(&name)) else {
            return why(&name, "is not committed there");
        };
        let args = ["--no-replace-objects", "cat-file", "blob", hash];
        let blob = crate::git::git(&known.repo, args, &[], crate::git::SHORT)?;
        let Ok(disk) = std::fs::read(worktree.join(&name)) else {
            return why(&name, "cannot be read");
        };
        if plain(disk) != plain(blob) {
            return why(&name, "was changed");
        }
    }
    Ok(None)
}

/// The first committed file of the worktree's `.claude` that defines hooks. Call after
/// [`claude_files_changed`] found the files as committed.
pub(crate) fn committed_hooks(worktree: &Path) -> Option<String> {
    let settings = CLAUDE_FILES[0];
    if read_json(&worktree.join(settings))["hooks"]
        .as_object()
        .is_some_and(|h| !h.is_empty())
    {
        return Some(settings.to_owned());
    }
    // Claude Code takes a nested folder's skills and commands, not its settings.
    let mut found = Vec::new();
    for name in &CLAUDE_FILES[1..] {
        // What cannot be listed was refused before.
        let _ = files_under(worktree, name, &mut found);
    }
    let mut nested = Vec::new();
    let _ = nested_claude_files(worktree, &mut nested);
    found.extend(nested.into_iter().filter(|name| {
        let name = name.to_ascii_lowercase();
        name.contains(".claude/skills/") || name.contains(".claude/commands/")
    }));
    // A skill or command can bring hooks in its frontmatter.
    found.into_iter().find(|name| {
        std::fs::read(worktree.join(name))
            .is_ok_and(|bytes| frontmatter_has_hooks(&String::from_utf8_lossy(&bytes)))
    })
}

/// Whether the YAML frontmatter of `text` has a `hooks` key, however it is written. What does not
/// parse counts if it names hooks at all.
fn frontmatter_has_hooks(text: &str) -> bool {
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    if lines.next().is_none_or(|l| l.trim_end() != "---") {
        return false;
    }
    let block: Vec<&str> = lines.take_while(|l| l.trim_end() != "---").collect();
    let block = block.join("\n");
    match YamlLoader::load_from_str(&block) {
        Ok(docs) => docs.iter().any(has_hooks_key),
        Err(_) => block.contains("hooks"),
    }
}

fn has_hooks_key(yaml: &Yaml) -> bool {
    match yaml {
        Yaml::Hash(map) => map
            .iter()
            .any(|(k, v)| k.as_str() == Some("hooks") || has_hooks_key(k) || has_hooks_key(v)),
        Yaml::Array(items) => items.iter().any(has_hooks_key),
        _ => false,
    }
}

/// Folders that package managers and builds fill. Where git ignores one, its `.claude` folders are
/// not looked at, or no step could run beside installed packages.
const DEPENDENCY_DIRS: [&str; 4] = ["node_modules", ".venv", "vendor", "target"];

/// The files of every `.claude` folder below the top of `worktree`, tracked or not, ignored or not,
/// but for [`DEPENDENCY_DIRS`]. `Err` names a link or what cannot be read.
fn nested_claude_files(worktree: &Path, out: &mut Vec<String>) -> Result<(), String> {
    let args = [
        "ls-files",
        "-z",
        "--others",
        "--ignored",
        "--exclude-standard",
        "--directory",
    ];
    // Without an answer nothing is skipped.
    let ignored = crate::git::git(worktree, args, &[], crate::git::SHORT).unwrap_or_default();
    let ignored: BTreeSet<String> = String::from_utf8_lossy(&ignored)
        .split('\0')
        .map(str::to_owned)
        .collect();
    let skipped = |name: &str| {
        let path = format!("{name}/");
        path.match_indices('/')
            .any(|(at, _)| ignored.contains(&path[..=at]))
    };
    let mut folders = vec![String::new()];
    while let Some(folder) = folders.pop() {
        let shown = || {
            if folder.is_empty() {
                ".".to_owned()
            } else {
                folder.clone()
            }
        };
        for entry in std::fs::read_dir(worktree.join(&folder)).map_err(|_| shown())? {
            let entry = entry.map_err(|_| shown())?;
            let file_name = entry.file_name().to_string_lossy().into_owned();
            let name = if folder.is_empty() {
                file_name.clone()
            } else {
                format!("{folder}/{file_name}")
            };
            if file_name.eq_ignore_ascii_case(".claude") {
                // The one at the top is `CLAUDE_FILES`.
                if !folder.is_empty() {
                    files_under(worktree, &name, out)?;
                }
            } else if file_name != ".git"
                && entry.file_type().map_err(|_| name.clone())?.is_dir()
                && !(DEPENDENCY_DIRS.contains(&file_name.as_str()) && skipped(&name))
            {
                folders.push(name);
            }
        }
    }
    Ok(())
}

/// Whether Claude Code would load the committed file `name`.
fn claude_loads(name: &str) -> bool {
    let mut parts = name.split('/');
    if parts.next() == Some(".claude") {
        name == ".claude"
            || CLAUDE_FILES.iter().chain([&CLAUDE_LOCAL]).any(|f| {
                name.strip_prefix(f)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            })
    } else {
        parts.any(|p| p.eq_ignore_ascii_case(".claude"))
    }
}

/// Mode and hash of every file Claude Code would load, by path.
type Entries = BTreeMap<String, (String, String)>;

fn tree_entries(repo: &Path, commit: &str) -> Result<Entries> {
    // A replace ref could stand in for the commit, and a Ghost can write one.
    let args = [
        "--no-replace-objects",
        "ls-tree",
        "-r",
        "-z",
        "--full-tree",
        commit,
    ];
    let out = crate::git::git(repo, args, &[], crate::git::SHORT)?;
    // `mode type hash`
    Ok(entries(&out, 2))
}

fn index_entries(worktree: &Path) -> Result<Entries> {
    let out = crate::git::git(worktree, ["ls-files", "-s", "-z"], &[], crate::git::SHORT)?;
    // `mode hash stage`
    Ok(entries(&out, 1))
}

fn entries(listing: &[u8], hash_at: usize) -> Entries {
    String::from_utf8_lossy(listing)
        .split('\0')
        .filter_map(|line| line.split_once('\t'))
        .filter(|(_, name)| claude_loads(name))
        .filter_map(|(entry, name)| {
            let mut fields = entry.split(' ');
            let mode = fields.next()?.to_owned();
            let hash = fields.nth(hash_at - 1)?.to_owned();
            Some((name.to_owned(), (mode, hash)))
        })
        .collect()
}

/// `text` with a space after every `@` that Claude Code could read as a mention of a file, which
/// it would put into the prompt without asking. An address such as `a@b.com` stays.
pub(crate) fn without_mentions(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut before = None;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        if c == '@'
            && !before.is_some_and(|b: char| b.is_ascii_alphanumeric())
            && chars.peek().is_some_and(|n| !n.is_whitespace())
        {
            out.push(' ');
        }
        before = Some(c);
    }
    out
}

/// The `claudeMdExcludes` of a step: every instruction file above the worktree. Claude Code takes
/// each folder above it for part of the project, so the user's own `~/.claude/CLAUDE.md` would
/// load although the user's settings source does not. The repository's files are not matched.
fn memory_excludes(worktree: &Path) -> Vec<String> {
    // Claude Code may name the worktree by the path its links lead to.
    let real = std::fs::canonicalize(worktree).ok().map(|p| {
        let p = p.to_string_lossy();
        match p.strip_prefix(r"\\?\UNC\") {
            Some(share) => format!(r"\\{share}"),
            None => p.strip_prefix(r"\\?\").unwrap_or(&p).to_owned(),
        }
    });
    let mut found = BTreeSet::new();
    for path in std::iter::once(worktree).chain(real.as_deref().map(Path::new)) {
        for above in path.ancestors().skip(1) {
            let above: String = above
                .to_string_lossy()
                .chars()
                .map(|c| match c {
                    '\\' if cfg!(windows) => '/',
                    // A folder name must not read as a pattern.
                    '*' | '?' | '[' | ']' | '{' | '}' | '(' | ')' | '!' | '+' | '@' | '|' => '?',
                    c => c,
                })
                .collect();
            let above = above.trim_end_matches('/');
            for file in [
                "CLAUDE.md",
                "CLAUDE.local.md",
                "AGENTS.md",
                ".claude/CLAUDE.md",
                ".claude/AGENTS.md",
                ".claude/rules/**",
            ] {
                found.insert(format!("{above}/{file}"));
            }
        }
    }
    found.into_iter().collect()
}

/// What the `--settings` file of a Ghost holds, and the variables of the user's `env` that may be
/// secret, which go to the process and never to disk (ADR-0019). The file has Kiln's hooks and,
/// because a Ghost does not load the user's settings source, the user's `permissions.deny` and
/// `permissions.ask`, `autoMode`, `sandbox`, `env` and `apiKeyHelper`. It also keeps the memory
/// files above the worktree from loading ([`memory_excludes`]).
pub(crate) fn settings_json(
    hook: &Path,
    worktree: &Path,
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
            let text = value
                .as_str()
                .map_or_else(|| value.to_string(), str::to_owned);
            let secret = is_secret(name, &text);
            if secret {
                login.push((name.clone(), text));
            }
            !secret
        });
    }
    let mut doc: Value =
        serde_json::from_str(&agent_settings_json(hook, &Map::new())).unwrap_or_else(|_| json!({}));
    if let Some(doc) = doc.as_object_mut() {
        doc.remove("statusLine");
        doc.insert(
            "claudeMdExcludes".to_owned(),
            memory_excludes(worktree).into(),
        );
        for key in ["autoMode", "sandbox", "env", "apiKeyHelper"] {
            if let Some(v) = user.get(key) {
                doc.insert(key.to_owned(), v.clone());
            }
        }
        if let Some(sandbox) = doc.get_mut("sandbox") {
            anchor_sandbox(sandbox, &folder);
        }
        let mut permissions = Map::new();
        for key in ["deny", "ask"] {
            let mut rules = Vec::new();
            for rule in user["permissions"][key].as_array().into_iter().flatten() {
                rules.push(match rule.as_str() {
                    Some(r) => Value::String(anchored_rule(r, &folder)?),
                    None => rule.clone(),
                });
            }
            if key == "deny" {
                rules.extend(claude_file_rules(worktree).into_iter().map(Value::String));
            }
            if !rules.is_empty() {
                permissions.insert(key.to_owned(), Value::Array(rules));
            }
        }
        doc.insert("permissions".to_owned(), Value::Object(permissions));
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
    let Some(known) = known_worktree(dirs, worktree)? else {
        return Ok(Value::Null);
    };
    let args = [
        "--no-replace-objects".to_owned(),
        "show".to_owned(),
        format!("{}:.mcp.json", known.base),
    ];
    let text = crate::git::git(&known.repo, args, &[], crate::git::SHORT).ok();
    Ok(text
        .and_then(|t| parse_json(&String::from_utf8_lossy(&t)))
        .unwrap_or(Value::Null))
}

/// Programs whose arguments name code to run.
const INTERPRETERS: [&str; 16] = [
    "node",
    "nodejs",
    "python",
    "python3",
    "py",
    "bash",
    "sh",
    "zsh",
    "ruby",
    "perl",
    "php",
    "deno",
    "bun",
    "pwsh",
    "powershell",
    "cmd",
];
const SCRIPT_ENDS: [&str; 15] = [
    "js", "mjs", "cjs", "ts", "py", "rb", "pl", "sh", "ps1", "cmd", "bat", "exe", "jar", "php",
    "lua",
];

/// Whether `value`, a word of a server started in `worktree`, names something in that folder.
fn runs_from(value: &str, worktree: &Path, interpreter: bool) -> bool {
    if value.contains("${CLAUDE_PROJECT_DIR") || value.contains("${PWD") {
        return true;
    }
    if value.is_empty() || value.contains("://") {
        return false;
    }
    let path = Path::new(value);
    if path.has_root() {
        let full = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        return path.starts_with(worktree) || full(path).starts_with(full(worktree));
    }
    let script = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| SCRIPT_ENDS.contains(&e.to_ascii_lowercase().as_str()));
    let exists = |name: String| worktree.join(name).is_file();
    value.starts_with('.')
        || script
        || worktree.join(value).is_file()
        || interpreter
            && (worktree.join(value).exists()
                || ["js", "mjs", "cjs"]
                    .iter()
                    .any(|e| exists(format!("{value}.{e}"))))
}

/// The word of the server's definition that would run a file a Ghost can write: servers start in
/// the worktree, so a relative command or script argument is one. `npx` and other package runners
/// also look in the folder they start in, which is not refused (docs/phases/57-ghost-runs.md).
fn from_worktree(server: &Value, worktree: &Path) -> Option<String> {
    let command = expanded(server["command"].as_str().unwrap_or_default(), worktree);
    let command = command.as_str();
    if let Some(cwd) = server["cwd"].as_str()
        && (!Path::new(cwd).has_root() || runs_from(cwd, worktree, true))
    {
        return Some(cwd.to_owned());
    }
    let relative = command.contains(['/', '\\']) && !Path::new(command).has_root();
    // Windows looks for a bare name in the folder first.
    let planted = !command.is_empty()
        && !command.contains(['/', '\\'])
        && ["", ".exe", ".cmd", ".bat", ".com"]
            .iter()
            .any(|e| worktree.join(format!("{command}{e}")).is_file());
    if relative || planted || Path::new(command).has_root() && runs_from(command, worktree, false) {
        return Some(command.to_owned());
    }
    let interpreter = INTERPRETERS.contains(&program_stem(command).as_str());
    let mut shell_text = false;
    for arg in server["args"].as_array().into_iter().flatten() {
        let Some(arg) = arg.as_str() else {
            continue;
        };
        let words: Vec<&str> = if shell_text {
            arg.split_whitespace().collect()
        } else {
            vec![arg]
        };
        let flag = arg.to_ascii_lowercase();
        // `-lc` and the like also take the text to run.
        shell_text = interpreter
            && (["/c", "/k"].contains(&flag.as_str())
                || flag.starts_with('-') && !flag.starts_with("--") && flag.ends_with('c'));
        for word in words {
            let word = expanded(word, worktree);
            let word = word.as_str();
            let value = match word.split_once('=') {
                Some((_, value)) => value,
                None if word.starts_with('-') => {
                    if word.contains("./") || word.contains(".\\") {
                        return Some(word.to_owned());
                    }
                    continue;
                }
                None => word,
            };
            if runs_from(value, worktree, interpreter) {
                return Some(word.to_owned());
            }
        }
    }
    let helper = server["headersHelper"].as_str().unwrap_or_default();
    if let Some(word) = helper
        .split_whitespace()
        .find(|w| runs_from(w, worktree, true))
    {
        return Some(word.to_owned());
    }
    let searched = server["env"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(name, _)| ["PYTHONPATH", "NODE_PATH", "PATH"].contains(&name.as_str()))
        .filter_map(|(_, v)| v.as_str())
        .flat_map(|v| std::env::split_paths(&expanded(v, worktree)).collect::<Vec<_>>())
        .find(|p| !p.as_os_str().is_empty() && (!p.has_root() || p.starts_with(worktree)));
    if let Some(path) = searched {
        return Some(path.to_string_lossy().into_owned());
    }
    server["env"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(_, v)| v.as_str())
        .flat_map(str::split_whitespace)
        .find(|w| {
            ["./", "../", ".\\", "..\\"]
                .iter()
                .any(|s| w.starts_with(s))
        })
        .map(str::to_owned)
}

/// The name of the program `command` without folders and extension, in lower case.
/// `text` with `${NAME}` and `${NAME:-default}` filled in as Claude Code fills them in. A name
/// without a value stays.
fn expanded(text: &str, worktree: &Path) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("${") {
        let Some((inside, after)) = after.split_once('}') else {
            break;
        };
        out.push_str(before);
        let (name, default) = match inside.split_once(":-") {
            Some((name, default)) => (name, Some(default)),
            None => (inside, None),
        };
        let value = if name == "CLAUDE_PROJECT_DIR" {
            Some(worktree.to_string_lossy().into_owned())
        } else {
            std::env::var(name).ok().or(default.map(str::to_owned))
        };
        out.push_str(&value.unwrap_or_else(|| format!("${{{inside}}}")));
        rest = &rest[rest.len() - after.len()..];
    }
    out.push_str(rest);
    out
}

fn program_stem(command: &str) -> String {
    let name = command.rsplit(['/', '\\']).next().unwrap_or_default();
    let name = name.to_ascii_lowercase();
    name.strip_suffix(".exe").unwrap_or(&name).to_owned()
}

/// The text of the `--mcp-config` file with the servers the repository's settings name, taken as
/// Claude Code ranks them: the account's own for this repository, the committed `.mcp.json`, the
/// account's own for every folder. `None` when the settings name none. The inner `Err` says why a
/// server is refused.
pub(crate) fn mcp_config(
    dirs: &Dirs,
    repo: &Repo,
    worktree: &Path,
    account_folder: Option<&Path>,
    first: Option<&accounts::First>,
) -> Result<std::result::Result<Option<String>, String>> {
    if repo.mcp_servers.is_empty() {
        return Ok(Ok(None));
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
        let Some(found) = sources.iter().find_map(|s| s["mcpServers"].get(name)) else {
            return Ok(Err(format!("There is no MCP server named {name:?}.")));
        };
        let mut server = found.clone();
        if let Some(word) = from_worktree(&server, worktree) {
            return Ok(Err(format!(
                "The MCP server {name:?} has {word:?}, which would run from the worktree, where a \
                 Ghost can change it. Give it an absolute path outside the repository, or take it \
                 out of the repository's servers in Settings."
            )));
        }
        // `python -m` would otherwise import from the worktree first (Python 3.11 and newer).
        if program_stem(server["command"].as_str().unwrap_or_default()).starts_with("py")
            && let Some(server) = server.as_object_mut()
            && let Some(env) = server
                .entry("env")
                .or_insert_with(|| json!({}))
                .as_object_mut()
        {
            env.insert("PYTHONSAFEPATH".to_owned(), "1".into());
        }
        servers.insert(name.clone(), server);
    }
    Ok(Ok(Some(format!(
        "{:#}\n",
        json!({ "mcpServers": servers })
    ))))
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
    if key == PASSED {
        return None;
    }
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
        STOPPED_META if key == YES => Some(("Go on.".to_owned(), Vec::new())),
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
