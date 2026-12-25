//! Proposals (ADR-0022): a Skill, a hook or a Script that an agent asks to have saved, on a
//! card.
//!
//! The draft is untrusted text that ends up in Claude Code's folders:
//! - the card stores its path and SHA-256; showing and saving read it again and refuse other
//!   bytes, so what is saved is what was shown;
//! - drafts that look secret or hold control or invisible characters are refused;
//! - nothing is overwritten, a `settings.json` only gains one entry and has a backup, and what a
//!   save added can be taken back while it is unchanged.

pub mod hook;
mod skill;

use std::ffi::OsString;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;

use crate::cards::{Card, CardKind, CardOption, CardStore, Label};
use crate::decide::{ANSWER_WORDS, MAX_OPEN_PER_SESSION};
use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::events::format_ts;
use crate::git::repo_info;
use crate::scripts::card::{self as script, visible};
use crate::scripts::looks_secret;
use crate::session::{SessionId, SessionRecord};
use crate::settings::write_atomic;

/// `meta.type` of Skill and hook cards; a proposed Script has a Script card.
pub const META_TYPE: &str = "proposal";
pub const SAVE_PROJECT: &str = "save_project";
pub const SAVE_ALL: &str = "save_all";
pub const DISMISS: &str = script::DISMISS;
pub const MAX_BYTES: usize = 8 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Skill,
    Hook,
    Script,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Skill => "skill",
            Self::Hook => "hook",
            Self::Script => "script",
        }
    }
}

/// Where a Skill or hook is saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destination {
    /// `.claude/` of the repository the card was raised in.
    Project,
    /// The first account's config folder ([`user_config`]).
    All,
}

impl Destination {
    pub fn from_option(option: &str) -> Option<Self> {
        match option {
            SAVE_PROJECT => Some(Self::Project),
            SAVE_ALL => Some(Self::All),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::All => "all",
        }
    }
}

#[derive(Debug)]
pub enum Outcome {
    /// Every broken rule; nothing was written.
    Refused(Vec<String>),
    /// `write` was false and no rule is broken.
    Valid,
    /// An open card proposes this already; the sighting is added to it.
    Added(Box<Card>),
    Raised(Box<Card>),
}

/// A Skill or hook card.
pub fn is_proposal(card: &Card) -> bool {
    card.meta["type"] == META_TYPE
}

/// Whether an agent asked for the card, so only the user answers it.
pub fn is_proposed(card: &Card) -> bool {
    is_proposal(card) || (script::is_script(card) && card.meta["draft"].is_string())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn sha(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn refused(why: impl Into<String>) -> Error {
    Error::Card(format!("{}; nothing was saved", why.into()))
}

/// A draft's bytes hashed and its text as it is shown and saved (no BOM, LF line ends).
pub(crate) struct DraftText {
    pub sha256: String,
    pub text: String,
}

/// Reads a draft under the rules all kinds share; `Err` lists every broken one.
pub(crate) fn read_draft(path: &Path) -> std::result::Result<DraftText, Vec<String>> {
    let unreadable = |e: std::io::Error| vec![format!("the draft cannot be read: {e}")];
    let meta = fs::symlink_metadata(path).map_err(unreadable)?;
    if !meta.is_file() {
        return Err(vec!["the draft must be a plain file".to_owned()]);
    }
    if meta.len() > MAX_BYTES as u64 {
        return Err(vec![format!(
            "the draft is {} bytes, at most {MAX_BYTES}",
            meta.len()
        )]);
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes))
        .map_err(unreadable)?;
    if bytes.len() > MAX_BYTES {
        return Err(vec![format!(
            "the draft is {} bytes or more, at most {MAX_BYTES}",
            bytes.len()
        )]);
    }
    let sha256 = sha(&bytes);
    let Ok(text) = String::from_utf8(bytes) else {
        return Err(vec!["the draft is not UTF-8 text".to_owned()]);
    };
    let text = text
        .strip_prefix('\u{feff}')
        .unwrap_or(&text)
        .replace("\r\n", "\n");
    let mut broken = Vec::new();
    if text.trim().is_empty() {
        broken.push("the draft is empty".to_owned());
    }
    if let Some(c) = text.chars().find(|c| !visible(*c)) {
        broken.push(format!(
            "the draft has a control or invisible character (U+{:04X})",
            u32::from(c)
        ));
    }
    if looks_secret(&text) {
        broken.push("the draft holds what looks like a secret".to_owned());
    }
    if broken.is_empty() {
        Ok(DraftText { sha256, text })
    } else {
        Err(broken)
    }
}

/// The full text of a proposed card's draft, to show it. Fails unless it is the file the card was
/// raised for.
pub fn draft_of(card: &Card) -> Result<String> {
    let (Some(path), Some(sha256)) = (card.meta["draft"].as_str(), card.meta["sha256"].as_str())
    else {
        return Err(refused("the card names no draft"));
    };
    let draft = read_draft(Path::new(path)).map_err(|rules| refused(rules.join("; ")))?;
    if draft.sha256 != sha256 {
        return Err(refused("the draft changed since the card was raised"));
    }
    Ok(draft.text)
}

/// The first account's config folder: `CLAUDE_CONFIG_DIR` unless it is one Kiln made for a
/// further account, else `~/.claude`.
pub fn user_config(dirs: &Dirs, env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let get = |k: &str| env(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    get("CLAUDE_CONFIG_DIR")
        .filter(|dir| !crate::accounts::in_app_data(dirs, dir))
        .or_else(|| get(home).map(|h| h.join(".claude")))
}

/// The project of a folder: its repository, else the folder itself; `None` when it is gone.
pub(crate) fn project_of(cwd: &str) -> Option<String> {
    // A bare folder name (a retro record of another computer) is not one.
    if !Path::new(cwd).is_absolute() || !Path::new(cwd).is_dir() {
        return None;
    }
    let project = repository(cwd).unwrap_or_else(|| PathBuf::from(cwd));
    Some(project.to_string_lossy().into_owned())
}

/// The repository (the main checkout, not a linked worktree) of a Session's folder.
fn repository(cwd: &str) -> Option<PathBuf> {
    let info = repo_info(Path::new(cwd)).ok()??;
    match info.common_dir.parent() {
        Some(main) if info.common_dir.ends_with(".git") => Some(main.to_path_buf()),
        _ => Some(info.toplevel),
    }
}

/// What the draft is, checked: its name, the key that says "the same proposal", and the card.
struct Proposed {
    key: String,
    card: Card,
}

fn options(project: bool) -> Vec<CardOption> {
    let option = |key: &str, label: &str| CardOption {
        key: key.into(),
        label: label.into(),
        ..Default::default()
    };
    let mut out = Vec::new();
    if project {
        out.push(option(SAVE_PROJECT, "Save for this project"));
    }
    out.push(option(SAVE_ALL, "Save for all projects"));
    out.push(option(DISMISS, "No"));
    out
}

fn build(
    session: &SessionRecord,
    kind: Kind,
    path: &Path,
    draft: &DraftText,
) -> std::result::Result<Proposed, Vec<String>> {
    let shown = path.to_string_lossy().into_owned();
    let workspace = session.workspace.clone();
    if kind == Kind::Script {
        let (key, card) = script::proposed_card(path, &shown, draft, workspace)?;
        return Ok(Proposed { key, card });
    }
    let repo = repository(&session.cwd);
    let mut meta = json!({
        "type": META_TYPE,
        "what": kind.as_str(),
        "draft": shown,
        "sha256": draft.sha256,
        "repo": repo.as_ref().map(|r| r.to_string_lossy()),
    });
    let (key, name, title, body, label) = match kind {
        Kind::Skill => {
            let name = skill::parse(&draft.text)?;
            (
                format!("skill:{name}"),
                name.clone(),
                format!("New skill: {name}"),
                "Claude reads it when its description fits the work.".to_owned(),
                Label::Skill,
            )
        }
        Kind::Hook | Kind::Script => {
            let h = hook::parse(&draft.text)?;
            let script = h.script.as_ref();
            let same = [
                h.event.as_str(),
                &h.matcher,
                &h.command,
                script.map_or("", |s| s.content.as_str()),
            ]
            .join("\0");
            meta["event"] = json!(h.event);
            meta["matcher"] = json!(h.matcher);
            meta["command"] = json!(h.command);
            (
                format!("hook:{}", &sha(same.as_bytes())[..16]),
                script.map_or_else(|| h.event.clone(), |s| s.name.clone()),
                format!("New hook: {}", h.event),
                hook::when(&h),
                Label::Hook,
            )
        }
    };
    meta["key"] = json!(key);
    meta["name"] = json!(name);
    let mut card = Card::new(CardKind::Decision, title, workspace);
    card.label = Some(label);
    card.body_md = body;
    card.options = options(repo.is_some());
    card.meta = meta;
    Ok(Proposed { key, card })
}

fn check_why(why: &str) -> std::result::Result<String, Vec<String>> {
    let why = why.trim();
    let mut broken = Vec::new();
    if why.is_empty() {
        broken.push("why is missing".to_owned());
    }
    if !why.chars().all(|c| c != '\n' && c != '\t' && visible(c)) {
        broken.push("why must be one line of visible text".to_owned());
    }
    if looks_secret(why) {
        broken.push("why holds what looks like a secret".to_owned());
    }
    let words = why
        .split_whitespace()
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .count();
    if words > ANSWER_WORDS {
        broken.push(format!("why has {words} words, at most {ANSWER_WORDS}"));
    }
    if broken.is_empty() {
        Ok(why.to_owned())
    } else {
        Err(broken)
    }
}

/// Checks the draft at `file` (relative to `base`) and, when `write` is set, raises its card or
/// adds the sighting to the open one. `why` is the sentence saying what it would save the user.
#[allow(clippy::too_many_arguments)]
pub fn propose(
    store: &CardStore,
    session: &SessionRecord,
    base: &Path,
    kind: Kind,
    file: &str,
    why: &str,
    write: bool,
) -> Result<Outcome> {
    let id = SessionId::parse(&session.id)?;
    let path = base.join(file);
    let why = check_why(why);
    let proposed = fs::canonicalize(&path)
        .map_err(|e| vec![format!("the draft cannot be read: {e}")])
        .and_then(|real| {
            if fs::symlink_metadata(&path).is_ok_and(|m| m.is_symlink()) {
                return Err(vec!["the draft must be a plain file".to_owned()]);
            }
            let real = plain(&real);
            let draft = read_draft(&real)?;
            build(session, kind, &real, &draft)
        });
    let (mut proposed, why) = match (proposed, why) {
        (Ok(p), Ok(w)) => (p, w),
        (p, w) => {
            let mut rules = p.err().unwrap_or_default();
            rules.extend(w.err().unwrap_or_default());
            return Ok(Outcome::Refused(rules));
        }
    };
    let _lock = if write {
        Some(crate::decide::lock(store)?)
    } else {
        None
    };
    let log = store.load()?;
    let same: Vec<&Card> = log
        .cards
        .iter()
        .filter(|c| c.workspace == session.workspace && is_proposed(c))
        .filter(|c| c.meta["key"] == proposed.key.as_str())
        .collect();
    if same
        .iter()
        .any(|c| c.resolved.as_ref().is_some_and(|r| r.option_key == DISMISS))
    {
        return Ok(Outcome::Refused(vec![
            "the user said no to this proposal".to_owned(),
        ]));
    }
    if kind == Kind::Script && script::is_saved(Path::new(&session.workspace), &proposed.key) {
        return Ok(Outcome::Refused(vec![
            "this Script is saved already".to_owned(),
        ]));
    }
    // A "No" holds for the Workspace; an open card only takes sightings of its own repository.
    let open = same
        .iter()
        .find(|c| c.is_open() && c.meta["repo"] == proposed.card.meta["repo"]);
    let adds_none = open.is_some_and(|c| c.session.as_ref() == Some(&id) || draft_of(c).is_ok());
    if !adds_none {
        let mine = log
            .cards
            .iter()
            .filter(|c| c.is_open() && is_proposed(c) && c.session.as_ref() == Some(&id))
            .count();
        if mine >= MAX_OPEN_PER_SESSION {
            return Ok(Outcome::Refused(vec![format!(
                "this Session has {mine} open proposals, at most {MAX_OPEN_PER_SESSION}: \
                 the user must answer one"
            )]));
        }
    }
    if !write {
        return Ok(Outcome::Valid);
    }
    let sighting = json!({
        "session": id.as_str(),
        "why": why,
        "ts": format_ts(OffsetDateTime::now_utc()),
    });
    let mut evidence = Vec::new();
    let mut stale = None;
    if let Some(open) = open {
        evidence = open.meta["evidence"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if draft_of(open).is_ok() {
            let mut card = (*open).clone();
            if !evidence
                .iter()
                .any(|e| e["session"] == sighting["session"] && e["why"] == sighting["why"])
            {
                evidence.push(sighting);
                card.meta["evidence"] = json!(evidence);
                store.append_updated(&card.id, &card.title, &card.meta)?;
            }
            return Ok(Outcome::Added(Box::new(card)));
        }
        stale = Some(open.id.clone());
    }
    evidence.push(sighting);
    let card = &mut proposed.card;
    card.meta["evidence"] = json!(evidence);
    card.answer = Some(why);
    card.session = Some(id);
    store.append_created(card)?;
    if let Some(old) = stale {
        store.append_resolved(&old, crate::decide::REPLACED, OffsetDateTime::now_utc())?;
    }
    Ok(Outcome::Raised(Box::new(proposed.card)))
}

/// Without the Windows verbatim prefix `canonicalize` adds.
fn plain(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\UNC\") {
        Some(rest) => PathBuf::from(format!(r"\\{rest}")),
        None => PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)),
    }
}

/// The change to a `settings.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsChange {
    pub path: PathBuf,
    pub old: Option<String>,
    pub new: String,
}

/// What saving a card to one place would write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub name: String,
    /// New files and their text.
    pub files: Vec<(PathBuf, String)>,
    pub settings: Option<SettingsChange>,
    /// Files that already have the name: saving is refused until another one is picked.
    pub taken: Vec<PathBuf>,
    /// The command as it goes into `settings.json`, for a hook.
    pub command: Option<String>,
}

/// A project's folder may come with the repository, so no part of it may be a link elsewhere.
fn no_links(root: &Path, target: &Path) -> Result<()> {
    let mut at = root.to_path_buf();
    for part in target.strip_prefix(root).unwrap_or(target).components() {
        at.push(part);
        if fs::symlink_metadata(&at).is_ok_and(|m| m.is_symlink()) {
            return Err(refused(format!("{} is a link", at.display())));
        }
    }
    Ok(())
}

/// What saving the card `to` would write, after checking the draft again. `name` is the user's
/// new name for a Skill or a hook's script; `user_dir` is [`user_config`].
pub fn plan(card: &Card, to: Destination, name: Option<&str>, user_dir: &Path) -> Result<Plan> {
    if !is_proposal(card) {
        return Err(refused("the card is no Skill or hook proposal"));
    }
    let text = draft_of(card)?;
    let repo = match to {
        Destination::Project => {
            let repo = card.meta["repo"]
                .as_str()
                .map(PathBuf::from)
                .ok_or_else(|| refused("the proposal has no repository"))?;
            if !repo.is_dir() {
                return Err(refused(format!("{} is gone", repo.display())));
            }
            Some(repo)
        }
        Destination::All => None,
    };
    let root = repo
        .as_ref()
        .map_or_else(|| user_dir.to_path_buf(), |r| r.join(".claude"));
    let guard = |path: &Path| repo.as_ref().map_or(Ok(()), |r| no_links(r, path));
    let broken = |rules: Vec<String>| refused(rules.join("; "));

    if card.meta["what"] == Kind::Skill.as_str() {
        let old = skill::parse(&text).map_err(broken)?;
        let new = name.map_or_else(|| old.clone(), str::to_owned);
        if !skill::safe_name(&new) {
            return Err(refused("a name is at most 64 of `a-z`, `0-9` and `-`"));
        }
        let text = if new == old {
            text
        } else {
            skill::renamed(&text, &new)
        };
        let folder = root.join("skills").join(&new);
        let file = folder.join("SKILL.md");
        guard(&file)?;
        let taken = if fs::symlink_metadata(&folder).is_ok() {
            vec![if file.exists() { file.clone() } else { folder }]
        } else {
            Vec::new()
        };
        return Ok(Plan {
            name: new,
            files: vec![(file, text)],
            settings: None,
            taken,
            command: None,
        });
    }

    let mut h = hook::parse(&text).map_err(broken)?;
    if let Some(new) = name {
        let Some(s) = &mut h.script else {
            return Err(refused("a hook without a script has no name"));
        };
        s.name = new.to_owned();
        let again = json!({
            "event": h.event, "command": h.command,
            "script": {"name": new, "content": ""},
        });
        hook::parse(&again.to_string()).map_err(broken)?;
    }
    let mut files = Vec::new();
    let mut taken = Vec::new();
    let mut command = h.command.clone();
    if let Some(s) = &h.script {
        let file = root.join("hooks").join(&s.name);
        guard(&file)?;
        if fs::symlink_metadata(&file).is_ok() {
            taken.push(file.clone());
        }
        let path = if repo.is_some() {
            format!("$CLAUDE_PROJECT_DIR/.claude/hooks/{}", s.name)
        } else {
            let path = file.to_string_lossy().replace('\\', "/");
            if path.contains(['"', '$', '`']) {
                return Err(refused("the config folder's path cannot be quoted"));
            }
            path
        };
        command = command.replace(hook::SCRIPT_MARK, &format!("\"{path}\""));
        files.push((file, s.content.clone()));
    }
    let path = root.join("settings.json");
    guard(&path)?;
    let old = match fs::read_to_string(&path) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(refused(format!("{} cannot be read: {e}", path.display()))),
    };
    let new = hook::add_entry(old.as_deref(), &h.event, &hook::group(&h.matcher, &command))
        .map_err(|why| refused(format!("{}: {why}", path.display())))?;
    Ok(Plan {
        name: h.script.map_or(h.event, |s| s.name),
        files,
        settings: Some(SettingsChange { path, old, new }),
        taken,
        command: Some(command),
    })
}

fn create_file(path: &Path, text: &str) -> Result<()> {
    let write = || -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        file.write_all(text.as_bytes())?;
        #[cfg(unix)]
        if text.starts_with("#!") {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o755))?;
        }
        Ok(())
    };
    write().map_err(|e| Error::io("create", path, e))
}

/// A `settings.json` of the user's may be a link to their dotfiles: the file behind it changes.
fn replace_file(path: &Path, text: &str) -> Result<()> {
    let target = fs::canonicalize(path).map_or_else(|_| path.to_path_buf(), |p| plain(&p));
    let mode = fs::metadata(&target).ok().map(|m| m.permissions());
    write_atomic(&target, text.as_bytes())?;
    if let Some(mode) = mode {
        fs::set_permissions(&target, mode).map_err(|e| Error::io("write", &target, e))?;
    }
    Ok(())
}

/// Writes an approved card's Skill or hook. Call it only after the user has seen [`draft_of`].
/// The result is the card's `meta.saved`, which [`undo`] reads.
fn save(card: &Card, to: Destination, name: Option<&str>, user_dir: &Path) -> Result<Value> {
    let plan = plan(card, to, name, user_dir)?;
    if let Some(path) = plan.taken.first() {
        return Err(refused(format!(
            "{} is there already: pick a new name",
            path.display()
        )));
    }
    let mut created: Vec<PathBuf> = Vec::new();
    let write = |created: &mut Vec<PathBuf>| -> Result<Value> {
        for (path, text) in &plan.files {
            create_file(path, text)?;
            created.push(path.clone());
        }
        let mut settings = Value::Null;
        if let Some(s) = &plan.settings {
            let backup = match &s.old {
                Some(old) => {
                    let backup = s
                        .path
                        .with_file_name(format!("settings.json.kiln-backup-{}", card.id));
                    let _ = fs::remove_file(&backup);
                    create_file(&backup, old)?;
                    Some(backup)
                }
                None => None,
            };
            if let Err(e) = replace_file(&s.path, &s.new) {
                backup.iter().for_each(|b| {
                    let _ = fs::remove_file(b);
                });
                return Err(e);
            }
            settings = json!({
                "path": s.path.to_string_lossy(),
                "sha256": sha(s.new.as_bytes()),
                "backup": backup.map(|b| b.to_string_lossy().into_owned()),
                "backup_sha256": s.old.as_ref().map(|o| sha(o.as_bytes())),
            });
        }
        Ok(json!({
            "to": to.as_str(),
            "name": plan.name,
            "created": plan.files.iter().map(|(p, t)| {
                json!({"path": p.to_string_lossy(), "sha256": sha(t.as_bytes())})
            }).collect::<Vec<_>>(),
            "settings": settings,
        }))
    };
    let saved = write(&mut created);
    if saved.is_err() {
        for path in &created {
            let _ = fs::remove_file(path);
        }
    }
    saved
}

/// The files a saved card changed.
pub fn saved_files(card: &Card) -> Vec<PathBuf> {
    let saved = &card.meta["saved"];
    saved["created"]
        .as_array()
        .into_iter()
        .flatten()
        .chain([&saved["settings"]])
        .filter_map(|f| f["path"].as_str().map(PathBuf::from))
        .collect()
}

/// Saves for the card's `option`, and records on the still open card what was written.
pub(crate) fn carry_out(
    store: &CardStore,
    dirs: &Dirs,
    card: &Card,
    option: &str,
    name: Option<&str>,
) -> Result<Value> {
    let Some(to) = Destination::from_option(option) else {
        return Ok(card.meta.clone());
    };
    let user_dir = user_config(dirs, |k| std::env::var_os(k))
        .ok_or_else(|| refused("the home folder is unknown"))?;
    // Two saves at once would each rewrite the same `settings.json` and one entry would be lost.
    let _lock = crate::decide::lock(store)?;
    let log = store.load()?;
    let card = log.find(&card.id)?;
    if !card.is_open() || card.meta["saved"].is_object() {
        return Err(refused(format!("card {} is saved or answered", card.id)));
    }
    let mut meta = card.meta.clone();
    meta["saved"] = save(card, to, name, &user_dir)?;
    store.append_updated(&card.id, &card.title, &meta)?;
    let name = meta["saved"]["name"].as_str().unwrap_or(&card.title);
    let _ = crate::savings::mark(dirs, &format!("Proposal saved: {name}"));
    Ok(meta)
}

/// Takes back what saving the resolved card `id` added, only while every file is as it was left.
/// For the user alone: the app calls it.
pub fn undo(store: &CardStore, id: &str) -> Result<Vec<PathBuf>> {
    let _lock = crate::decide::lock(store)?;
    let log = store.load()?;
    let card = log.find(id)?;
    let saved = &card.meta["saved"];
    if card.is_open() || !saved.is_object() || card.meta["undone"] == true {
        return Err(Error::Card(format!("card {id} saved nothing")));
    }
    let changed = |path: &str| {
        Error::Card(format!(
            "{path} changed since it was saved; nothing was taken back"
        ))
    };
    let is = |path: &str, sha256: &Value| {
        fs::read(path).is_ok_and(|b| sha256.as_str() == Some(sha(&b).as_str()))
    };
    let mut created = Vec::new();
    for f in saved["created"].as_array().into_iter().flatten() {
        let path = f["path"].as_str().unwrap_or_default();
        if !is(path, &f["sha256"]) {
            return Err(changed(path));
        }
        created.push(PathBuf::from(path));
    }
    let settings = &saved["settings"];
    let mut done = created.clone();
    if let Some(path) = settings["path"].as_str() {
        if !is(path, &settings["sha256"]) {
            return Err(changed(path));
        }
        match settings["backup"].as_str() {
            Some(backup) => {
                if !is(backup, &settings["backup_sha256"]) {
                    return Err(changed(backup));
                }
                let old = fs::read_to_string(backup)
                    .map_err(|e| Error::io("read", Path::new(backup), e))?;
                replace_file(Path::new(path), &old)?;
                let _ = fs::remove_file(backup);
            }
            None => fs::remove_file(path).map_err(|e| Error::io("remove", Path::new(path), e))?,
        }
        done.push(PathBuf::from(path));
    }
    for path in &created {
        fs::remove_file(path).map_err(|e| Error::io("remove", path, e))?;
        if path.ends_with("SKILL.md")
            && let Some(folder) = path.parent()
        {
            let _ = fs::remove_dir(folder);
        }
    }
    let mut meta = card.meta.clone();
    meta["undone"] = json!(true);
    store.append_updated(&card.id, &card.title, &meta)?;
    Ok(done)
}

#[cfg(test)]
#[path = "proposals/tests.rs"]
mod tests;
