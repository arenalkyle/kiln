//! Git worktrees Kiln makes for Ghosts (ADR-0021), in `<local app data>/worktrees/<repo>/<ticket>`.
//! Kiln keeps its own list of them in `worktrees.json` and removes only what is on it. Removing
//! never uses force, never deletes a branch, and refuses work that is not committed or not pushed.
//! Call it off the UI thread.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{LONG, SHORT, git, repo_info};
use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::settings::write_atomic;

/// Current format version of the list.
pub const WORKTREES_VERSION: u64 = 1;

const TITLE_CHARS: usize = 40;

/// One worktree Kiln made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Worktree {
    /// The main checkout it was made from.
    pub repo: PathBuf,
    pub path: PathBuf,
    pub branch: String,
    /// The commit `base` named when the worktree was made.
    pub base: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<String>,
    pub ticket: String,
    /// `git worktree add` has not finished: the folder may be partial.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unfinished: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Serialize, Deserialize)]
struct List {
    v: u64,
    worktrees: Vec<Worktree>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    removed: Vec<Removed>,
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Removed {
    path: PathBuf,
    repo: PathBuf,
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

/// `ghost/<ticket>-<short title>`.
pub fn ghost_branch(ticket: &str, title: &str) -> String {
    let mut slug = String::new();
    for c in title.chars() {
        if slug.len() >= TITLE_CHARS {
            break;
        }
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        format!("ghost/{ticket}")
    } else {
        format!("ghost/{ticket}-{slug}")
    }
}

/// `name` as one folder name.
fn component(name: &str) -> String {
    let last = name
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default();
    let safe: String = last
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let safe = safe.trim_matches(['.', ' ']);
    if safe.is_empty() {
        "repo".to_owned()
    } else {
        safe.to_owned()
    }
}

/// Whether `git worktree add` got to the end of its checkout: git keeps its entry for the
/// worktree locked until then, also when it is killed from outside.
fn checked_out(path: &Path) -> bool {
    fs::read_to_string(path.join(".git")).is_ok_and(|text| {
        text.strip_prefix("gitdir: ").is_some_and(|dir| {
            let dir = path.join(dir.trim_end());
            dir.is_dir() && !dir.join("locked").exists()
        })
    })
}

/// The same folder, however it is written.
fn same(a: &Path, b: &Path) -> bool {
    let full = |p: &Path| {
        fs::canonicalize(p).unwrap_or_else(|_| {
            match (p.parent().map(fs::canonicalize), p.file_name()) {
                (Some(Ok(parent)), Some(name)) => parent.join(name),
                _ => p.to_path_buf(),
            }
        })
    };
    a == b || full(a) == full(b)
}

fn text(dir: &Path, args: &[&str]) -> Result<String> {
    let out = git(dir, args, &[], SHORT)?;
    Ok(String::from_utf8_lossy(&out).trim().to_owned())
}

fn commit_of(repo: &Path, rev: &str) -> Option<String> {
    let rev = format!("{rev}^{{commit}}");
    text(
        repo,
        &["rev-parse", "--verify", "--quiet", "--end-of-options", &rev],
    )
    .ok()
    .filter(|s| !s.is_empty())
}

/// Whether any of `tips` has a commit that is neither on a remote nor part of `base`.
fn unpushed(repo: &Path, tips: &[&str], base: &str) -> Result<bool> {
    let mut args = vec!["rev-list", "--max-count=1"];
    args.extend_from_slice(tips);
    args.extend(["--not", "--remotes", base]);
    Ok(!text(repo, &args)?.is_empty())
}

fn refused(path: &Path, why: &str) -> Error {
    Error::Git(format!("{} {why}", path.display()))
}

/// The worktrees of one local app data folder.
#[derive(Debug, Clone)]
pub struct Worktrees {
    data: PathBuf,
}

impl Worktrees {
    pub fn new(dirs: &Dirs) -> Self {
        Self {
            data: dirs.data_dir().to_path_buf(),
        }
    }

    fn file(&self) -> PathBuf {
        self.data.join("worktrees.json")
    }

    /// Held while the list is read and written.
    fn lock(&self) -> Result<fs::File> {
        let path = self.data.join("worktrees.lock");
        let open = || -> std::io::Result<fs::File> {
            fs::create_dir_all(&self.data)?;
            let file = fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&path)?;
            file.lock()?;
            Ok(file)
        };
        open().map_err(|e| Error::io("lock", &path, e))
    }

    /// A list this build cannot read is an error: writing over it would forget its worktrees.
    fn load(&self) -> Result<List> {
        let path = self.file();
        let text = match fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(List {
                    v: WORKTREES_VERSION,
                    worktrees: Vec::new(),
                    removed: Vec::new(),
                    extra: serde_json::Map::new(),
                });
            }
            Err(e) => return Err(Error::io("read", &path, e)),
        };
        let list: List = serde_json::from_str(&text).map_err(|e| Error::Parse {
            path: path.clone(),
            message: e.to_string(),
        })?;
        if list.v != WORKTREES_VERSION {
            return Err(Error::Parse {
                path,
                message: format!("version {} is not {WORKTREES_VERSION}", list.v),
            });
        }
        Ok(list)
    }

    fn save(&self, list: &List) -> Result<()> {
        let text = serde_json::to_string_pretty(list).map_err(|e| Error::Serialize {
            what: "worktree list",
            message: e.to_string(),
        })?;
        write_atomic(&self.file(), text.as_bytes())
    }

    /// The worktrees Kiln made and has not removed; a folder may have been deleted since.
    pub fn list(&self) -> Result<Vec<Worktree>> {
        Ok(self.load()?.worktrees)
    }

    /// Where the worktree of `ticket` in the repository `name` goes.
    pub fn path_for(&self, name: &str, ticket: &str) -> PathBuf {
        self.data
            .join("worktrees")
            .join(component(name))
            .join(component(ticket))
    }

    pub(crate) fn place(
        &self,
        repo: &Path,
        name: &str,
        ticket: &str,
        branch: String,
        workspace: &str,
        elsewhere: &[(PathBuf, Option<PathBuf>)],
    ) -> Result<(PathBuf, String)> {
        let info = repo_info(repo)?.ok_or_else(|| refused(repo, "is not a git repository"))?;
        let main = info.main_checkout();
        let path = self.path_for(name, ticket);
        let suffix = &workspace[..8];
        let own = self.path_for(name, &format!("{ticket}-{suffix}"));
        let known = self.list()?;
        let holds = |tree: &Path| elsewhere.iter().any(|(h, _)| same(h, tree));
        let others =
            |w: &Worktree| holds(&w.path) || w.workspace.as_ref().is_some_and(|o| o != workspace);
        let left_branch = elsewhere.iter().any(|(tree, of_ticket)| {
            of_ticket.as_ref().is_some_and(|r| same(r, &main))
                && tree.file_name() == path.file_name()
        }) && commit_of(&main, &format!("refs/heads/{branch}")).is_some();
        let taken = holds(&path)
            || left_branch
            || known.iter().any(|w| {
                (same(&w.path, &path) || (w.branch == branch && same(&w.repo, &main))) && others(w)
            });
        Ok(if taken || known.iter().any(|w| same(&w.path, &own)) {
            (own, format!("{branch}-{suffix}"))
        } else {
            (path, branch)
        })
    }

    /// A worktree of `repo` on `branch`, started at `base`. A branch that exists is checked out
    /// as it is. The worktree Kiln already has for this Ticket and branch is returned again.
    pub fn add(
        &self,
        repo: &Path,
        name: &str,
        ticket: &str,
        branch: &str,
        base: &str,
    ) -> Result<Worktree> {
        self.add_at(
            self.path_for(name, ticket),
            repo,
            ticket,
            branch,
            base,
            None,
        )
    }

    pub(crate) fn set_start(&self, path: &Path, start: &str) -> Result<()> {
        let _lock = self.lock()?;
        let mut list = self.load()?;
        if let Some(found) = list.worktrees.iter_mut().find(|w| same(&w.path, path)) {
            found.start = Some(start.to_owned());
            self.save(&list)?;
        }
        Ok(())
    }

    pub(crate) fn add_at(
        &self,
        path: PathBuf,
        repo: &Path,
        ticket: &str,
        branch: &str,
        base: &str,
        workspace: Option<&str>,
    ) -> Result<Worktree> {
        let info = repo_info(repo)?.ok_or_else(|| refused(repo, "is not a git repository"))?;
        let main = info.main_checkout();
        if commit_of(&main, "HEAD").is_none() && commit_of(&main, base).is_none() {
            return Err(refused(repo, "has no commits yet"));
        }
        let base_id = commit_of(&main, base)
            .ok_or_else(|| refused(repo, &format!("has no commit {base:?}")))?;
        text(&main, &["check-ref-format", "--branch", branch])?;

        let _lock = self.lock()?;
        let mut list = self.load()?;
        if let Some(i) = list.worktrees.iter().position(|w| same(&w.path, &path)) {
            let known = list.worktrees[i].clone();
            if path.exists() {
                if known.unfinished {
                    return Err(refused(&path, "was not made completely: delete the folder"));
                }
                if known.branch == branch && same(&known.repo, &main) {
                    let mut known = known;
                    if known.workspace.is_none() && workspace.is_some() {
                        known.workspace = workspace.map(str::to_owned);
                        list.worktrees[i].workspace.clone_from(&known.workspace);
                        self.save(&list)?;
                    }
                    return Ok(known);
                }
                return Err(refused(&path, "is in use by another branch or repository"));
            }
            if known.unfinished {
                // A killed add leaves git's entry locked; failing here only means it is not.
                let args = [
                    OsStr::new("worktree"),
                    OsStr::new("unlock"),
                    path.as_os_str(),
                ];
                let _ = git(&known.repo, args, &[], SHORT);
            }
            drop_missing(&known)?;
            list.worktrees.remove(i);
            self.save(&list)?;
        } else if path.exists() {
            return Err(refused(&path, "exists and Kiln did not make it"));
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| Error::io("create", parent, e))?;
        }
        let exists = commit_of(&main, &format!("refs/heads/{branch}")).is_some();
        let mut args: Vec<&OsStr> = vec!["worktree".as_ref(), "add".as_ref()];
        if exists {
            args.extend([path.as_os_str(), branch.as_ref()]);
        } else {
            args.extend([
                "--no-track".as_ref(),
                "-b".as_ref(),
                branch.as_ref(),
                path.as_os_str(),
                base_id.as_ref(),
            ]);
        }
        let start = list
            .worktrees
            .iter()
            .find(|w| w.branch == base && same(&w.repo, &main))
            .map(|w| w.start.as_ref().unwrap_or(&w.base).clone());
        // A branch that exists started where it left `base`, not at what `base` is now.
        let base_id = exists
            .then(|| text(&main, &["merge-base", &base_id, branch]).ok())
            .flatten()
            .map(|id| id.trim().to_owned())
            .unwrap_or_else(|| base_id.clone());
        let made = Worktree {
            repo: main.clone(),
            path: path.clone(),
            branch: branch.to_owned(),
            base: base_id.clone(),
            start,
            ticket: ticket.to_owned(),
            unfinished: true,
            workspace: workspace.map(str::to_owned),
            extra: serde_json::Map::new(),
        };
        // Listed first and as unfinished: a killed or failing add can leave a partial folder.
        list.worktrees.push(made.clone());
        self.save(&list)?;
        if let Err(e) = git(&main, args, &[], LONG) {
            if !path.exists() {
                list.worktrees.pop();
                self.save(&list)?;
            } else if !e.to_string().contains("timed out")
                && checked_out(&path)
                && let Some(last) = list.worktrees.last_mut()
            {
                // git ended by itself and kept the folder (a failing hook): it is complete.
                last.unfinished = false;
                self.save(&list)?;
            }
            return Err(e);
        }
        let mut made = made;
        made.unfinished = false;
        if let Some(last) = list.worktrees.last_mut() {
            last.unfinished = false;
        }
        self.save(&list)?;
        Ok(made)
    }

    /// Removes a worktree Kiln made. Refuses one that is not on Kiln's list, one that is no longer
    /// a linked worktree of its repository, and one with uncommitted or unpushed work. Ignored
    /// files do not count as work. The branch stays.
    pub fn remove(&self, path: &Path) -> Result<()> {
        let _lock = self.lock()?;
        let mut list = self.load()?;
        let i = list
            .worktrees
            .iter()
            .position(|w| same(&w.path, path))
            .ok_or_else(|| refused(path, "is a folder Kiln did not make"))?;
        let known = list.worktrees[i].clone();
        if known.path.exists() {
            remove_present(&known)?;
        } else {
            drop_missing(&known)?;
        }
        list.worktrees.remove(i);
        list.removed.retain(|r| !same(&r.path, &known.path));
        list.removed.push(Removed {
            path: known.path,
            repo: known.repo,
            extra: serde_json::Map::new(),
        });
        self.save(&list)
    }

    pub fn removed_repo(&self, cwd: &Path) -> Result<Option<PathBuf>> {
        let holds = |r: &Removed| cwd.ancestors().any(|folder| same(folder, &r.path));
        Ok(self.load()?.removed.into_iter().find(holds).map(|r| r.repo))
    }
}

fn remove_present(known: &Worktree) -> Result<()> {
    let path = known.path.as_path();
    let ours = repo_info(path)?.filter(|i| same(&i.toplevel, path));
    let main = repo_info(&known.repo)?;
    let linked = match (&ours, &main) {
        (Some(ours), Some(main)) => {
            same(&ours.common_dir, &main.common_dir) && !same(&ours.git_dir, &ours.common_dir)
        }
        _ => false,
    };
    if !linked {
        return Err(refused(path, "is no longer a worktree of its repository"));
    }
    let status = git(
        path,
        [
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ],
        &[],
        LONG,
    )?;
    if !status.is_empty() {
        return Err(refused(path, "has uncommitted work"));
    }
    let branch = format!("refs/heads/{}", known.branch);
    let mut tips = vec!["HEAD"];
    if commit_of(path, &branch).is_some() {
        tips.push(&branch);
    }
    if unpushed(path, &tips, &known.base)? {
        return Err(refused(path, "has commits that are not pushed"));
    }
    git(
        &known.repo,
        [
            OsStr::new("worktree"),
            OsStr::new("remove"),
            path.as_os_str(),
        ],
        &[],
        LONG,
    )?;
    Ok(())
}

/// The folder is gone: takes git's own entry for it away, unless that entry is all that holds
/// commits that are not pushed (a detached `HEAD`).
fn drop_missing(known: &Worktree) -> Result<()> {
    if repo_info(&known.repo)?.is_none() {
        return Ok(());
    }
    let listed = text(&known.repo, &["worktree", "list", "--porcelain"])?;
    let entry = listed.split("\n\n").find(|block| {
        block
            .lines()
            .find_map(|l| l.strip_prefix("worktree "))
            .is_some_and(|p| same(Path::new(p), &known.path))
    });
    let Some(entry) = entry else { return Ok(()) };
    let detached = entry.lines().any(|l| l.trim() == "detached");
    let head = entry.lines().find_map(|l| l.strip_prefix("HEAD "));
    if detached
        && let Some(head) = head
        && unpushed(&known.repo, &[head.trim()], &known.base)?
    {
        return Err(refused(&known.path, "has commits that are not pushed"));
    }
    git(
        &known.repo,
        [
            OsStr::new("worktree"),
            OsStr::new("remove"),
            known.path.as_os_str(),
        ],
        &[],
        LONG,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn a_checkout_is_done_once_git_has_unlocked_it() {
        let tmp = tempfile::tempdir().unwrap();
        let (tree, entry) = (tmp.path().join("tree"), tmp.path().join("entry"));
        fs::create_dir_all(&tree).unwrap();
        fs::create_dir_all(&entry).unwrap();
        assert!(!checked_out(&tree), "no .git yet");
        fs::write(tree.join(".git"), format!("gitdir: {}\n", entry.display())).unwrap();
        assert!(checked_out(&tree));
        fs::write(entry.join("locked"), "initializing").unwrap();
        assert!(!checked_out(&tree), "killed during the checkout");
    }
}
