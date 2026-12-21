//! Optional worktree per Ticket: `<worktrees dir>/<ticket id>` on the branch `kiln/<ticket id>`.

use std::path::{Path, PathBuf};

use super::{LONG, RepoInfo, SHORT, clean_path, git, repo_info, text};
use crate::error::{Error, Result};

/// A git worktree of a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    /// Short branch name; `None` on a detached HEAD.
    pub branch: Option<String>,
    pub head: Option<String>,
    /// True for the main checkout.
    pub main: bool,
}

impl Worktree {
    /// The Ticket ID when this is a `kiln/<ticket id>` worktree.
    pub fn ticket(&self) -> Option<&str> {
        self.branch.as_deref()?.strip_prefix("kiln/")
    }
}

/// What [`ensure`] found or made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ensured {
    pub worktree: Worktree,
    /// False when the worktree existed already and was reused.
    pub created: bool,
    /// Where a Session that asked for `cwd` should run: the same sub-folder inside the worktree.
    pub cwd: PathBuf,
}

/// Ticket IDs are used as folder and branch names: letters, digits, `-`, `_` and inner dots.
fn check_ticket_id(id: &str) -> Result<()> {
    let ok = !id.is_empty()
        && id.len() <= 64
        && !id.starts_with('.')
        && !id.ends_with('.')
        && !id.contains("..")
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if ok {
        Ok(())
    } else {
        Err(Error::Git(format!("{id:?} cannot name a worktree")))
    }
}

/// Where Ticket worktrees go: the Settings folder when set, else
/// `<repo parent>/<repo name>.worktrees` beside the main checkout.
pub fn root_dir(main_checkout: &Path, setting: &str) -> PathBuf {
    let setting = setting.trim();
    if !setting.is_empty() {
        return PathBuf::from(setting);
    }
    let name = main_checkout
        .file_name()
        .map_or_else(|| "repo".to_owned(), |n| n.to_string_lossy().into_owned());
    main_checkout
        .parent()
        .unwrap_or(main_checkout)
        .join(format!("{name}.worktrees"))
}

fn parse_list(text: &str, first_is_main: bool) -> Vec<Worktree> {
    let mut out = Vec::new();
    for block in text.split("\n\n") {
        let mut wt = Worktree {
            path: PathBuf::new(),
            branch: None,
            head: None,
            main: false,
        };
        let mut bare = false;
        for line in block.lines() {
            if let Some(p) = line.strip_prefix("worktree ") {
                wt.path = clean_path(p.trim());
            } else if let Some(h) = line.strip_prefix("HEAD ") {
                wt.head = Some(h.trim().to_owned()).filter(|h| h.chars().any(|c| c != '0'));
            } else if let Some(b) = line.strip_prefix("branch ") {
                wt.branch = Some(b.trim().trim_start_matches("refs/heads/").to_owned());
            } else if line.trim() == "bare" {
                bare = true;
            }
        }
        if wt.path.as_os_str().is_empty() || bare {
            continue;
        }
        wt.main = first_is_main && out.is_empty();
        out.push(wt);
    }
    out
}

/// The worktrees of the repository containing `dir`, the main checkout first.
pub fn list(dir: &Path) -> Result<Vec<Worktree>> {
    let info = repo_info(dir)?.ok_or_else(|| Error::NotAGitRepo(dir.to_path_buf()))?;
    list_of(&info)
}

fn list_of(info: &RepoInfo) -> Result<Vec<Worktree>> {
    let out = git(
        &info.main_checkout(),
        ["worktree", "list", "--porcelain"],
        &[],
        SHORT,
    )?;
    Ok(parse_list(&String::from_utf8_lossy(&out), true))
}

fn same_path(a: &Path, b: &Path) -> bool {
    let (a, b) = (
        clean_path(&a.to_string_lossy()),
        clean_path(&b.to_string_lossy()),
    );
    if cfg!(windows) {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

/// Creates (or reuses) the worktree of `ticket` for the repository containing `cwd`, based on
/// the current `HEAD` of the main checkout. `dir_setting` is Settings `worktrees_dir`.
pub fn ensure(cwd: &Path, dir_setting: &str, ticket: &str) -> Result<Ensured> {
    check_ticket_id(ticket)?;
    let info = repo_info(cwd)?.ok_or_else(|| Error::NotAGitRepo(cwd.to_path_buf()))?;
    let main = info.main_checkout();
    let path = root_dir(&main, dir_setting).join(ticket);
    let branch = format!("kiln/{ticket}");
    // Forget worktrees whose folder was deleted by hand.
    let _ = git(&main, ["worktree", "prune"], &[], SHORT);
    let existing = list_of(&info)?;
    let found = existing.iter().find(|w| same_path(&w.path, &path)).cloned();
    let (worktree, created) = match found {
        Some(w) if w.path.is_dir() => (w, false),
        _ => {
            if path.exists() && std::fs::read_dir(&path).is_ok_and(|mut d| d.next().is_some()) {
                return Err(Error::Git(format!(
                    "{} exists and is not a worktree",
                    path.display()
                )));
            }
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| Error::io("create", parent, e))?;
            }
            let branch_exists = git(
                &main,
                [
                    "show-ref",
                    "--verify",
                    "--quiet",
                    &format!("refs/heads/{branch}"),
                ],
                &[],
                SHORT,
            )
            .is_ok();
            if branch_exists {
                git(
                    &main,
                    [
                        std::ffi::OsString::from("worktree"),
                        "add".into(),
                        path.clone().into_os_string(),
                        branch.clone().into(),
                    ],
                    &[],
                    LONG,
                )?;
            } else {
                if super::head_commit(&main).is_none() {
                    return Err(Error::Git(
                        "the repository has no commits yet; commit once before using a worktree"
                            .into(),
                    ));
                }
                git(
                    &main,
                    [
                        std::ffi::OsString::from("worktree"),
                        "add".into(),
                        "-b".into(),
                        branch.clone().into(),
                        path.clone().into_os_string(),
                        "HEAD".into(),
                    ],
                    &[],
                    LONG,
                )?;
            }
            let made = list_of(&info)?
                .into_iter()
                .find(|w| same_path(&w.path, &path))
                .ok_or_else(|| Error::Git("git did not register the worktree".into()))?;
            (made, true)
        }
    };
    let relative = cwd
        .canonicalize()
        .ok()
        .map(|c| clean_path(&c.to_string_lossy()))
        .and_then(|c| c.strip_prefix(&info.toplevel).map(Path::to_path_buf).ok())
        .unwrap_or_default();
    let inside = worktree.path.join(relative);
    let cwd = if inside.is_dir() {
        inside
    } else {
        worktree.path.clone()
    };
    Ok(Ensured {
        worktree,
        created,
        cwd,
    })
}

/// True when the worktree has uncommitted changes, untracked files included.
pub fn is_dirty(path: &Path) -> Result<bool> {
    Ok(!text(&git(path, ["status", "--porcelain"], &[], SHORT)?).is_empty())
}

/// Removes the worktree of `ticket` (the branch is kept). Refuses when it has uncommitted
/// changes, untracked files included, unless `force`.
pub fn remove(dir: &Path, ticket: &str, force: bool) -> Result<Worktree> {
    check_ticket_id(ticket)?;
    let all = list(dir)?;
    let wt = all
        .into_iter()
        .find(|w| !w.main && w.ticket().is_some_and(|t| t.eq_ignore_ascii_case(ticket)))
        .ok_or_else(|| Error::Git(format!("no worktree for {ticket}")))?;
    if !force && is_dirty(&wt.path)? {
        return Err(Error::Git(format!(
            "worktree {} has uncommitted changes; commit them or use --force",
            wt.path.display()
        )));
    }
    let mut args: Vec<std::ffi::OsString> = vec!["worktree".into(), "remove".into()];
    if force {
        args.push("--force".into());
    }
    args.push(wt.path.clone().into_os_string());
    let info = repo_info(dir)?.ok_or_else(|| Error::NotAGitRepo(dir.to_path_buf()))?;
    git(&info.main_checkout(), args, &[], LONG)?;
    Ok(wt)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn porcelain_list_is_parsed() {
        let text = "worktree /r/main\nHEAD 0123456789abcdef\nbranch refs/heads/main\n\n\
                    worktree /r/main.worktrees/kiln-1\nHEAD 89abcdef01234567\nbranch refs/heads/kiln/kiln-1\n\n\
                    worktree /r/d\nHEAD 89abcdef01234567\ndetached\n";
        let list = parse_list(text, true);
        assert_eq!(list.len(), 3);
        assert!(list[0].main && !list[1].main);
        assert_eq!(list[1].ticket(), Some("kiln-1"));
        assert_eq!(list[2].branch, None);
    }

    #[test]
    fn ticket_ids_that_could_escape_are_refused() {
        assert!(check_ticket_id("kiln-12.1").is_ok());
        for bad in ["", "../x", "a/b", ".hidden", "a..b", "a b", "x."] {
            assert!(check_ticket_id(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn default_root_sits_beside_the_repo() {
        assert_eq!(
            root_dir(Path::new("/w/proj"), ""),
            Path::new("/w").join("proj.worktrees")
        );
        assert_eq!(root_dir(Path::new("/w/proj"), " /x/y "), Path::new("/x/y"));
    }
}
