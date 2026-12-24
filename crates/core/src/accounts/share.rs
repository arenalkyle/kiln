//! What the accounts share (ADR-0019), brought up to date before each start in a further account.
//! The first account's folder is only ever read.
//!
//! [`LINKED`] folders are links to the first account's (junctions on Windows). A folder that cannot
//! be followed as a link is copied like the files, and so is `plugins`, which Claude Code fills
//! with absolute paths below the account's own folder. Nothing is ever written or deleted through
//! a link: one in the way is removed, not what it points to.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::{ENV_CLAUDE_DIR, First, LOGIN_ENV};
use crate::error::{Error, Result};
use crate::settings::write_atomic;

/// Folders linked to the first account's.
pub const LINKED: [&str; 5] = ["skills", "agents", "commands", "rules", "output-styles"];
const COPIED: &str = "plugins";
const FILES: [&str; 2] = ["settings.json", "keybindings.json"];
const MEMORY: &str = "CLAUDE.md";
const SETTINGS: &str = "settings.json";
/// Keys of `settings.json` that are a login; so are [`LOGIN_ENV`] and [`ENV_CLAUDE_DIR`] in `env`.
const LOGIN_KEYS: [&str; 2] = ["apiKeyHelper", "forceLoginOrgUUID"];
/// Files of `plugins` that hold absolute paths below the config folder.
const PATHED: [&str; 2] = [
    "plugins/installed_plugins.json",
    "plugins/known_marketplaces.json",
];
/// Never shared, whatever includes them.
const PRIVATE: [&str; 4] = [
    ".credentials.json",
    ".claude.json",
    "history.jsonl",
    "projects",
];
const BACKUP: &str = ".kiln-backup";
const RECORD: &str = ".kiln-share.json";
const VERSION: u32 = 1;
const INCLUDE_DEPTH: usize = 5;
const FOLDER_DEPTH: usize = 32;

/// What was last copied into an account's folder (`docs/FORMATS.md`, "Claude accounts").
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
struct Copied {
    version: u32,
    /// SHA-256 of each copied file, by its path in the folder with `/`.
    #[serde(default)]
    files: BTreeMap<String, String>,
    /// `mcpServers` was written from the first account.
    #[serde(default)]
    mcp: bool,
}

struct Share<'a> {
    first: &'a First,
    dir: &'a Path,
    copied: Copied,
    notices: Vec<String>,
    /// [`make_link`], except in tests.
    link: fn(&Path, &Path) -> bool,
}

fn io(op: &'static str, path: &Path) -> impl FnOnce(std::io::Error) -> Error {
    let path = path.to_path_buf();
    move |e| Error::io(op, path, e)
}

pub(super) fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// Removes a link, never what it points to.
pub(super) fn unlink(path: &Path) -> Result<()> {
    fs::remove_dir(path)
        .or_else(|_| fs::remove_file(path))
        .map_err(io("remove", path))
}

#[cfg_attr(not(unix), allow(clippy::permissions_set_readonly_false))]
fn writable(path: &Path) {
    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        if perms.readonly() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                perms.set_mode(perms.mode() | 0o200);
            }
            #[cfg(not(unix))]
            perms.set_readonly(false);
            let _ = fs::set_permissions(path, perms);
        }
    }
}

/// Deletes a folder. Links below it are removed as links.
pub(super) fn remove_tree(path: &Path) -> Result<()> {
    for entry in fs::read_dir(path).map_err(io("read", path))? {
        let entry = entry.map_err(io("read", path))?;
        let child = entry.path();
        let kind = entry.file_type().map_err(io("read", &child))?;
        if kind.is_symlink() {
            unlink(&child)?;
        } else if kind.is_dir() {
            remove_tree(&child)?;
        } else {
            writable(&child);
            fs::remove_file(&child).map_err(io("remove", &child))?;
        }
    }
    fs::remove_dir(path).map_err(io("remove", path))
}

fn real(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The real path of `path`, or of its nearest existing ancestor with the rest appended.
fn resolved(path: &Path) -> PathBuf {
    for ancestor in path.ancestors() {
        let (Ok(mut at), Ok(rest)) = (fs::canonicalize(ancestor), path.strip_prefix(ancestor))
        else {
            continue;
        };
        for part in rest.components() {
            match part {
                Component::ParentDir => {
                    at.pop();
                }
                Component::CurDir => {}
                part => at.push(part),
            }
        }
        return at;
    }
    path.to_path_buf()
}

/// One folder is the other or inside it. Neither needs to exist.
pub(super) fn overlap(a: &Path, b: &Path) -> bool {
    let (a, b) = (resolved(a), resolved(b));
    a.starts_with(&b) || b.starts_with(&a)
}

/// The link exists, can be followed by a process like this one, and leads to `target`.
fn leads_to(link: &Path, target: &Path) -> bool {
    fs::read_dir(link).is_ok()
        && matches!((fs::canonicalize(link), fs::canonicalize(target)), (Ok(a), Ok(b)) if a == b)
}

/// A junction, which needs no administrator. `false` when it cannot be made.
#[cfg(windows)]
fn make_link(target: &Path, link: &Path) -> bool {
    use std::os::windows::process::CommandExt;
    let (target, link) = (target.to_string_lossy(), link.to_string_lossy());
    if target.contains('%') || link.contains('%') {
        return false;
    }
    let link = link.replace('/', "\\");
    let target = target.replace('/', "\\");
    std::process::Command::new("cmd.exe")
        .raw_arg(format!(
            "/d /v:off /s /c \"mklink /J \"{link}\" \"{target}\"\""
        ))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(0x0800_0000)
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(unix)]
fn make_link(target: &Path, link: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A Claude runs in the folder: it keeps `sessions/<pid>.json` there.
fn claude_runs(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir.join("sessions")) else {
        return false;
    };
    entries.flatten().any(|e| {
        let name = e.file_name();
        name.to_string_lossy()
            .strip_suffix(".json")
            .and_then(|pid| pid.parse().ok())
            .is_some_and(crate::proc::is_alive)
    })
}

/// Takes the login keys out of `settings.json` and names them. Untouched bytes when there are none.
fn without_login(bytes: Vec<u8>) -> Result<(Vec<u8>, Vec<String>)> {
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_start_matches('\u{feff}').trim();
    if text.is_empty() {
        return Ok((bytes, Vec::new()));
    }
    let mut all: Map<String, Value> =
        serde_json::from_str(text).map_err(|_| Error::Session("it is not a JSON object".into()))?;
    let mut dropped = Vec::new();
    for key in LOGIN_KEYS {
        if all.remove(key).is_some() {
            dropped.push(key.to_owned());
        }
    }
    if let Some(env) = all.get_mut("env").and_then(Value::as_object_mut) {
        for key in LOGIN_ENV.into_iter().chain([ENV_CLAUDE_DIR]) {
            if env.remove(key).is_some() {
                dropped.push(format!("env.{key}"));
            }
        }
    }
    if dropped.is_empty() {
        return Ok((bytes, dropped));
    }
    let text = serde_json::to_vec_pretty(&all).map_err(|e| Error::Serialize {
        what: "settings.json",
        message: e.to_string(),
    })?;
    Ok((text, dropped))
}

/// Replaces a `from` folder at the start of any string in `value` with `to`.
fn repoint(value: &mut Value, from: &[String], to: &str) -> bool {
    // Windows paths match with either separator and any case. Both keep the byte length.
    let plain = |s: &str| {
        if cfg!(windows) {
            s.replace('\\', "/").to_ascii_lowercase()
        } else {
            s.to_owned()
        }
    };
    match value {
        Value::String(s) => {
            let found = from.iter().find(|f| {
                plain(s)
                    .strip_prefix(&plain(f))
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            });
            if let Some(found) = found {
                *s = format!("{to}{}", &s[found.len()..]);
            }
            found.is_some()
        }
        Value::Array(all) => all.iter_mut().fold(false, |n, v| repoint(v, from, to) | n),
        Value::Object(all) => all
            .values_mut()
            .fold(false, |n, v| repoint(v, from, to) | n),
        _ => false,
    }
}

/// The ways Claude Code may have written the folder `dir`.
fn spellings(dir: &Path) -> Vec<String> {
    let real = real(dir).to_string_lossy().into_owned();
    let real = real.strip_prefix(r"\\?\").unwrap_or(&real);
    [dir.to_string_lossy().as_ref(), real]
        .into_iter()
        .map(|s| s.trim_end_matches(['/', '\\']).to_owned())
        .filter(|s| !s.is_empty())
        .collect()
}

/// The relative paths a memory file includes with `@path`, outside code blocks and code spans.
fn includes(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut fenced = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        for outside in line.split('`').step_by(2) {
            for word in outside.split_whitespace() {
                if let Some(path) = word.strip_prefix('@') {
                    found.push(path.to_owned());
                }
            }
        }
    }
    found
}

/// `path` as seen from the folder of `from`, when it stays in the config folder and is not one of
/// the [`PRIVATE`] ones.
fn included(from: &str, path: &str) -> Option<String> {
    if path.starts_with('~') {
        return None;
    }
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for part in Path::new(path).components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::Normal(name) => parts.push(name.to_str()?),
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    let private = parts
        .iter()
        .any(|p| PRIVATE.iter().any(|x| p.eq_ignore_ascii_case(x)));
    (!private && !parts.is_empty()).then(|| parts.join("/"))
}

/// Brings the further account's folder up to date and returns what the user should be told.
/// Takes a while with many plugins: not for the UI thread.
pub fn share(first: &First, dir: &Path) -> Result<Vec<String>> {
    share_with(first, dir, make_link)
}

fn share_with(first: &First, dir: &Path, link: fn(&Path, &Path) -> bool) -> Result<Vec<String>> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let shares = first.dir.is_dir() && resolved(dir) != resolved(&first.dir);
    // Refused before anything is made: nothing is written below the first account's folder.
    if shares && overlap(dir, &first.dir) {
        return Err(Error::Session(
            "an account's folder cannot be inside the first account's, or hold it".into(),
        ));
    }
    fs::create_dir_all(dir).map_err(io("create", dir))?;
    if !shares {
        return Ok(Vec::new());
    }
    let record = dir.join(RECORD);
    let before: Copied = fs::read(&record)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .filter(|c: &Copied| c.version == VERSION)
        .unwrap_or_default();
    let mut share = Share {
        first,
        dir,
        copied: before.clone(),
        notices: Vec::new(),
        link,
    };
    share.copied.version = VERSION;
    let result = share.all();
    if share.copied != before {
        let text = serde_json::to_string(&share.copied).map_err(|e| Error::Serialize {
            what: "account share record",
            message: e.to_string(),
        })?;
        write_atomic(&record, text.as_bytes())?;
    }
    result.map(|()| share.notices)
}

impl Share<'_> {
    /// One thing that cannot be shared is a notice, and the others still are.
    fn all(&mut self) -> Result<()> {
        for name in LINKED {
            if let Err(e) = self.linked(name) {
                self.notices.push(format!("{name} is not shared: {e}"));
            }
        }
        if let Err(e) = self.folder(COPIED) {
            self.notices.push(format!("{COPIED} is not shared: {e}"));
        }
        for name in FILES {
            if let Err(e) = self.file(name) {
                self.notices.push(format!("{name} is not shared: {e}"));
            }
        }
        if let Err(e) = self.memory() {
            self.notices.push(format!("{MEMORY} is not shared: {e}"));
        }
        if let Err(e) = self.mcp() {
            self.notices
                .push(format!("MCP servers are not shared: {e}"));
        }
        Ok(())
    }

    fn has_copies(&self, name: &str) -> bool {
        let prefix = format!("{name}/");
        self.copied.files.keys().any(|k| k.starts_with(&prefix))
    }

    fn linked(&mut self, name: &str) -> Result<()> {
        let source = self.first.dir.join(name);
        let target = self.dir.join(name);
        let shared = source.is_dir();
        if is_link(&target) {
            if shared && leads_to(&target, &source) {
                return Ok(());
            }
            unlink(&target)?;
        }
        let free = !self.has_copies(name)
            && match fs::read_dir(&target) {
                Ok(mut entries) => entries.next().is_none(),
                Err(_) => !target.exists(),
            };
        if shared && free {
            if target.exists() {
                fs::remove_dir(&target).map_err(io("remove", &target))?;
            }
            if (self.link)(&source, &target) && leads_to(&target, &source) {
                return Ok(());
            }
            if is_link(&target) {
                unlink(&target)?;
            }
        }
        self.folder(name)
    }

    /// Copies a folder file by file, and removes the copies of files the first account no longer
    /// has.
    fn folder(&mut self, name: &str) -> Result<()> {
        if is_link(&self.dir.join(name)) {
            unlink(&self.dir.join(name))?;
        }
        let mut found = BTreeSet::new();
        let mut unread = Vec::new();
        let source = self.first.dir.join(name);
        if source.is_dir() {
            walk(&source, name, &mut Vec::new(), &mut found, &mut unread);
        }
        for rel in &found {
            if let Err(e) = self.file(rel) {
                self.notices.push(format!("{rel} is not shared: {e}"));
            }
        }
        for rel in &unread {
            self.notices.push(format!("{rel} could not be read"));
        }
        let prefix = format!("{name}/");
        let gone: Vec<String> = self
            .copied
            .files
            .keys()
            .filter(|k| k.starts_with(&prefix) && !found.contains(*k))
            .filter(|k| {
                !unread
                    .iter()
                    .any(|u| *k == u || k.starts_with(&format!("{u}/")))
            })
            .cloned()
            .collect();
        for rel in gone {
            self.removed(&rel)?;
        }
        Ok(())
    }

    /// The path of `rel` in the account's folder, with no link on the way or at the end.
    fn own_path(&self, rel: &str) -> Result<PathBuf> {
        let mut path = self.dir.to_path_buf();
        for part in rel.split('/') {
            path.push(part);
            if is_link(&path) {
                unlink(&path)?;
            }
        }
        Ok(path)
    }

    /// Copies one file of the first account when it differs from the last copy.
    fn file(&mut self, rel: &str) -> Result<()> {
        let source = self.first.dir.join(rel);
        if !source.is_file() {
            return if self.copied.files.contains_key(rel) {
                self.removed(rel)
            } else {
                Ok(())
            };
        }
        let target = self.own_path(rel)?;
        let meta = fs::metadata(&source).map_err(io("read", &source))?;
        let last = self.copied.files.get(rel);
        if last.is_some()
            && fs::metadata(&target).is_ok_and(|t| {
                t.is_file() && t.len() == meta.len() && t.modified().ok() == meta.modified().ok()
            })
        {
            return Ok(());
        }
        let bytes = fs::read(&source).map_err(io("read", &source))?;
        let (bytes, dropped) = self.shared_bytes(rel, bytes)?;
        let new = hash(&bytes);
        if target.exists() {
            let other = fs::read(&target).map_err(io("read", &target))?;
            if other == bytes {
                self.copied.files.insert(rel.to_owned(), new);
                return Ok(());
            }
            if last == Some(&new) {
                return Ok(());
            }
            if last != Some(&hash(&other)) && !rel.split('/').any(|p| p == ".git") {
                self.back_up(rel, &target)?;
            }
            writable(&target);
        }
        write_atomic(&target, &bytes)?;
        if let Ok(time) = meta.modified() {
            let file = fs::File::options().write(true).open(&target);
            let _ = file.and_then(|f| f.set_modified(time));
        }
        let _ = fs::set_permissions(&target, meta.permissions());
        self.copied.files.insert(rel.to_owned(), new);
        if !dropped.is_empty() {
            self.notices.push(format!(
                "{rel}: {} not shared, each account has its own login",
                dropped.join(", ")
            ));
        }
        Ok(())
    }

    /// What the account gets of a file, and the login keys left out of it.
    fn shared_bytes(&self, rel: &str, bytes: Vec<u8>) -> Result<(Vec<u8>, Vec<String>)> {
        if rel.eq_ignore_ascii_case(SETTINGS) {
            return without_login(bytes);
        }
        if PATHED.contains(&rel)
            && let Ok(mut value) = serde_json::from_slice::<Value>(&bytes)
            && let Some(to) = self.dir.to_str()
            && repoint(&mut value, &spellings(&self.first.dir), to)
        {
            let text = serde_json::to_vec_pretty(&value).map_err(|e| Error::Serialize {
                what: "plugin list",
                message: e.to_string(),
            })?;
            return Ok((text, Vec::new()));
        }
        Ok((bytes, Vec::new()))
    }

    /// Keeps the account's own version beside it, without replacing an earlier backup.
    fn back_up(&mut self, rel: &str, target: &Path) -> Result<()> {
        let name = target
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut backup = target.with_file_name(format!("{name}{BACKUP}"));
        let mut n = 1;
        while fs::symlink_metadata(&backup).is_ok() {
            n += 1;
            backup = target.with_file_name(format!("{name}{BACKUP}-{n}"));
        }
        fs::copy(target, &backup).map_err(io("back up", target))?;
        let kept = backup.file_name().unwrap_or_default().to_string_lossy();
        self.notices.push(format!(
            "{rel} was changed in both accounts: the first account's is used, the other is kept as {kept}"
        ));
        Ok(())
    }

    /// The first account no longer has `rel`: its copy goes unless it was changed here.
    fn removed(&mut self, rel: &str) -> Result<()> {
        let target = self.own_path(rel)?;
        let last = self.copied.files.remove(rel);
        if fs::read(&target).is_ok_and(|b| last == Some(hash(&b))) {
            writable(&target);
            fs::remove_file(&target).map_err(io("remove", &target))?;
            let mut parent = target.parent();
            while let Some(p) = parent.filter(|p| *p != self.dir) {
                if fs::remove_dir(p).is_err() {
                    break;
                }
                parent = p.parent();
            }
        }
        Ok(())
    }

    /// `CLAUDE.md` and what it includes by relative path.
    fn memory(&mut self) -> Result<()> {
        let mut seen = BTreeSet::new();
        let mut next = vec![MEMORY.to_owned()];
        for _ in 0..=INCLUDE_DEPTH {
            let mut deeper = Vec::new();
            for rel in next {
                if !seen.insert(rel.clone()) {
                    continue;
                }
                let source = self.first.dir.join(&rel);
                let private = fs::canonicalize(&source).is_ok_and(|real| {
                    real.file_name()
                        .is_some_and(|n| PRIVATE.iter().any(|x| n.eq_ignore_ascii_case(x)))
                });
                if private {
                    continue;
                }
                let head = rel.split('/').next().unwrap_or_default();
                if head != COPIED && !LINKED.contains(&head) {
                    self.file(&rel)?;
                }
                let text = fs::read_to_string(&source).unwrap_or_default();
                for path in includes(&text) {
                    let trimmed = path.trim_end_matches(['.', ',', ';', ':', ')']);
                    let found = [path.as_str(), trimmed]
                        .into_iter()
                        .filter_map(|p| included(&rel, p))
                        .find(|r| self.first.dir.join(r).is_file());
                    deeper.extend(found);
                }
            }
            next = deeper;
        }
        let gone: Vec<String> = self
            .copied
            .files
            .keys()
            .filter(|k| {
                let head = k.split('/').next().unwrap_or_default();
                head != COPIED
                    && !LINKED.contains(&head)
                    && !FILES.contains(&k.as_str())
                    && !seen.contains(*k)
                    && !self.first.dir.join(k).is_file()
            })
            .cloned()
            .collect();
        for rel in gone {
            self.removed(&rel)?;
        }
        Ok(())
    }

    /// Writes the first account's `mcpServers` into the other `.claude.json`, leaving its other
    /// keys. Not while a Claude runs there: it writes the file itself.
    fn mcp(&mut self) -> Result<()> {
        let read = |path: &Path| -> Result<Map<String, Value>> {
            let text = match fs::read_to_string(path) {
                Ok(text) => text,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
                Err(e) => return Err(Error::io("read", path, e)),
            };
            serde_json::from_str(text.trim_start_matches('\u{feff}'))
                .map_err(|_| Error::Session(format!("{} is not a JSON object", path.display())))
        };
        let servers = read(&self.first.json)?.remove("mcpServers");
        if servers.is_none() && !self.copied.mcp {
            return Ok(());
        }
        let path = self.dir.join(".claude.json");
        if is_link(&path) {
            unlink(&path)?;
        }
        let mut own = read(&path)?;
        if own.get("mcpServers") == servers.as_ref() {
            self.copied.mcp = servers.is_some();
            return Ok(());
        }
        if claude_runs(self.dir) {
            self.notices.push(
                "MCP servers are not brought up to date while a Claude runs in this account".into(),
            );
            return Ok(());
        }
        let replaces = own
            .get("mcpServers")
            .and_then(Value::as_object)
            .is_some_and(|o| !o.is_empty());
        self.copied.mcp = servers.is_some();
        match servers {
            Some(servers) => own.insert("mcpServers".into(), servers),
            None => own.remove("mcpServers"),
        };
        let text = serde_json::to_string_pretty(&own).map_err(|e| Error::Serialize {
            what: ".claude.json",
            message: e.to_string(),
        })?;
        let perms = fs::metadata(&path).ok().map(|m| m.permissions());
        write_atomic(&path, text.as_bytes())?;
        if replaces {
            self.notices.push(
                "the MCP servers of this account were replaced by the first account's".into(),
            );
        }
        #[cfg(unix)]
        let perms = perms.or_else(|| {
            use std::os::unix::fs::PermissionsExt;
            Some(fs::Permissions::from_mode(0o600))
        });
        if let Some(perms) = perms {
            fs::set_permissions(&path, perms).map_err(io("protect", &path))?;
        }
        Ok(())
    }
}

/// The files below `folder`, following links in it (a skill may be one). `above` holds the real
/// folders on the way, so that a link back up ends there.
fn walk(
    folder: &Path,
    rel: &str,
    above: &mut Vec<PathBuf>,
    found: &mut BTreeSet<String>,
    unread: &mut Vec<String>,
) {
    let here = real(folder);
    if above.contains(&here) || above.len() >= FOLDER_DEPTH {
        return;
    }
    let Ok(entries) = fs::read_dir(folder) else {
        unread.push(rel.to_owned());
        return;
    };
    above.push(here);
    for entry in entries {
        let Ok(entry) = entry else {
            unread.push(rel.to_owned());
            continue;
        };
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.contains(BACKUP) || name.eq_ignore_ascii_case(".credentials.json") {
            continue;
        }
        let path = entry.path();
        let rel = format!("{rel}/{name}");
        match fs::metadata(&path) {
            Ok(m) if m.is_dir() => walk(&path, &rel, above, found, unread),
            Ok(m) if m.is_file() => {
                found.insert(rel);
            }
            Ok(_) => {}
            Err(_) => unread.push(rel),
        }
    }
    above.pop();
}

#[cfg(test)]
mod tests;
