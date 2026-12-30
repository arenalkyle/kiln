//! What a repository's selector shows (17.2): the commits on the branch that are not on the base,
//! and the files and patches of a selected range. Runs git; call it off the UI thread.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::{ChangedFile, added_file, lines, read_text_file};
use crate::error::{Error, Result};
use crate::git::diff::{self, FileChange};
use crate::git::report::RepoDiff;
use crate::git::{LONG, SHORT, git, head_commit, repo_info, snapshot, text};

/// Commits listed at most; older ones are still part of [`Selection::All`].
pub const MAX_COMMITS: usize = 200;
/// Untracked files beyond this many are listed without line counts.
const MAX_COUNTED_FILES: usize = 500;

/// One commit of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub id: String,
    pub short: String,
    pub subject: String,
    /// Lines added and removed against the first parent (none for a merge).
    pub added: u64,
    pub removed: u64,
}

/// What a repository shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Selection {
    Uncommitted,
    /// Every listed commit plus the uncommitted changes.
    #[default]
    All,
    /// The commits from `oldest` to `newest` of the list, both included.
    Commits {
        newest: String,
        oldest: String,
    },
}

/// The two ends of a diff: commit or tree IDs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ends {
    pub from: String,
    /// `None` is the working tree.
    pub to: Option<String>,
}

fn verify(root: &Path, rev: &str) -> Option<String> {
    let spec = format!("{rev}^{{commit}}");
    git(
        root,
        ["rev-parse", "--verify", "--quiet", spec.as_str()],
        &[],
        SHORT,
    )
    .ok()
    .map(|o| text(&o))
    .filter(|h| !h.is_empty())
}

fn line_of(root: &Path, args: &[&str]) -> Option<String> {
    git(root, args, &[], SHORT)
        .ok()
        .map(|o| text(&o))
        .filter(|t| !t.is_empty())
}

/// The checked-out branch; `None` when `HEAD` is detached.
pub fn current_branch(root: &Path) -> Option<String> {
    line_of(root, &["symbolic-ref", "--quiet", "--short", "HEAD"])
}

/// The full ref of the default branch: `origin`'s `HEAD`, else `main` or `master` (remote
/// first), else `init.defaultBranch`. `None` when there is none of those.
pub fn default_branch(root: &Path) -> Option<String> {
    let head = line_of(
        root,
        &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"],
    );
    let configured = || {
        line_of(root, &["config", "--get", "init.defaultBranch"]).map(|n| format!("refs/heads/{n}"))
    };
    let fixed = [
        "refs/remotes/origin/main",
        "refs/remotes/origin/master",
        "refs/heads/main",
        "refs/heads/master",
    ];
    head.into_iter()
        .chain(fixed.map(str::to_owned))
        .find(|r| verify(root, r).is_some())
        .or_else(|| configured().filter(|r| verify(root, r).is_some()))
}

/// The ref the commit list is measured against: the open pull request's base branch `pr` when
/// this repository has it, else the default branch.
pub fn base_ref(root: &Path, pr: Option<&str>) -> Option<String> {
    pr.into_iter()
        .flat_map(|name| {
            [
                format!("refs/remotes/origin/{name}"),
                format!("refs/heads/{name}"),
            ]
        })
        .find(|r| verify(root, r).is_some())
        .or_else(|| default_branch(root))
}

/// The commits on the branch that are not on `base`, newest first.
///
/// At `let mut f = line.split('\t').map(|n| …`: `added removed path`; a binary file has `-` for
/// both.
pub fn branch_commits(root: &Path, base: &str) -> Result<Vec<Commit>> {
    if head_commit(root).is_none() {
        return Ok(Vec::new());
    }
    let range = format!("{base}..HEAD");
    let max = format!("--max-count={MAX_COMMITS}");
    let out = git(
        root,
        [
            "log",
            "--topo-order",
            "--no-show-signature",
            "--numstat",
            "--format=%x01%H%x00%h%x00%s",
            max.as_str(),
            range.as_str(),
            "--",
        ],
        &[],
        LONG,
    )?;
    let mut commits: Vec<Commit> = Vec::new();
    for line in String::from_utf8_lossy(&out).lines() {
        if let Some(head) = line.strip_prefix('\u{1}') {
            let mut f = head.splitn(3, '\0');
            if let (Some(id), Some(short), Some(subject)) = (f.next(), f.next(), f.next()) {
                commits.push(Commit {
                    id: id.to_owned(),
                    short: short.to_owned(),
                    subject: subject.to_owned(),
                    added: 0,
                    removed: 0,
                });
            }
        } else if let Some(c) = commits.last_mut() {
            let mut f = line.split('\t').map(|n| n.parse::<u64>().unwrap_or(0));
            c.added += f.next().unwrap_or(0);
            c.removed += f.next().unwrap_or(0);
        }
    }
    Ok(commits)
}

/// The ID of the empty tree in this repository's hash format.
fn empty_tree(root: &Path) -> Result<String> {
    let out = git(root, ["hash-object", "-t", "tree", "--stdin"], &[], SHORT)?;
    Ok(text(&out))
}

/// The ends of `selection`, measured against `base` (a ref, when there is one).
pub fn ends(root: &Path, base: Option<&str>, selection: &Selection) -> Result<Ends> {
    let head = match head_commit(root) {
        Some(h) => h,
        None => empty_tree(root)?,
    };
    Ok(match selection {
        Selection::Uncommitted => Ends {
            from: head,
            to: None,
        },
        Selection::All => Ends {
            from: base
                .and_then(|b| line_of(root, &["merge-base", b, "HEAD"]))
                .unwrap_or(head),
            to: None,
        },
        Selection::Commits { newest, oldest } => {
            let gone = |c: &str| Error::Git(format!("commit {c} is gone"));
            let oldest = verify(root, oldest).ok_or_else(|| gone(oldest))?;
            Ends {
                from: match verify(root, &format!("{oldest}^")) {
                    Some(parent) => parent,
                    None => empty_tree(root)?,
                },
                to: Some(verify(root, newest).ok_or_else(|| gone(newest))?),
            }
        }
    })
}

/// The files that differ between `ends`, sorted by path. Against the working tree, untracked
/// (not ignored) files are included.
///
/// At `.filter(|p| !p.ends_with('/') && …`: A trailing `/` is a repository nested inside this one;
/// it is its own group.
pub fn files(root: &Path, ends: &Ends) -> Result<Vec<ChangedFile>> {
    let run = |mode: &str| {
        let mut args = vec!["diff", mode, "-M", "-z", "--no-ext-diff", "--no-textconv"];
        args.push(&ends.from);
        args.extend(ends.to.as_deref());
        args.push("--");
        git(root, args, &[], LONG)
    };
    let status = diff::parse_status(&run("--name-status")?)?;
    let counts: BTreeMap<_, _> = diff::parse_numstat(&run("--numstat")?)
        .into_iter()
        .collect();
    let mut files: Vec<ChangedFile> = status
        .into_iter()
        .map(|(status, old_path, path)| {
            let (added, removed) = counts.get(&path).copied().unwrap_or((Some(0), Some(0)));
            ChangedFile {
                change: FileChange {
                    path,
                    old_path,
                    status,
                    added,
                    removed,
                },
                untracked: false,
            }
        })
        .collect();
    if ends.to.is_none() {
        let known: BTreeSet<String> = files.iter().map(|f| f.change.path.clone()).collect();
        let untracked = lines(root, &["ls-files", "-z", "--others", "--exclude-standard"])?;
        files.extend(
            untracked
                .into_iter()
                .filter(|p| !p.ends_with('/') && !known.contains(p))
                .enumerate()
                .map(|(i, p)| added_file(root, p, i < MAX_COUNTED_FILES)),
        );
        files.sort_by(|a, b| a.change.path.cmp(&b.change.path));
    }
    Ok(files)
}

/// A patch that adds all of an untracked file, which git has nothing to say about.
fn new_file_patch(root: &Path, path: &str) -> String {
    let header = format!("diff --git a/{path} b/{path}\nnew file mode 100644\n");
    let Some(content) = read_text_file(&root.join(path)) else {
        return format!("{header}Binary files /dev/null and b/{path} differ\n");
    };
    let mut out = format!(
        "{header}--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{} @@\n",
        content.lines().count()
    );
    for line in content.split_inclusive('\n') {
        out.push('+');
        out.push_str(line);
    }
    if !content.is_empty() && !content.ends_with('\n') {
        out.push_str("\n\\ No newline at end of file\n");
    }
    out
}

/// The unified patch of one of [`files`], with `context` lines around each change.
pub fn patch(root: &Path, ends: &Ends, file: &ChangedFile, context: u32) -> Result<String> {
    if file.untracked {
        return Ok(new_file_patch(root, &file.change.path));
    }
    let unified = format!("--unified={context}");
    let mut args = vec!["diff", "-M", "--no-color", "--no-ext-diff", "--no-textconv"];
    args.push(&unified);
    args.push(&ends.from);
    args.extend(ends.to.as_deref());
    args.push("--");
    args.extend(file.change.old_path.as_deref());
    args.push(&file.change.path);
    let out = git(root, args, &[], LONG)?;
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// `ends` as a diff between two commits, for a review: the working tree becomes a snapshot
/// commit that no ref keeps.
pub fn review_diff(root: &Path, ends: &Ends) -> Result<RepoDiff> {
    let not_a_repo = || Error::Git(format!("{} is not a git repository", root.display()));
    let info = repo_info(root)?.ok_or_else(not_a_repo)?;
    let live = ends.to.is_none();
    let to = match &ends.to {
        Some(to) => to.clone(),
        None => {
            snapshot::take(root, "kiln review")?
                .ok_or_else(not_a_repo)?
                .commit
        }
    };
    let files = diff::summary(&info.common_dir, &ends.from, &to)?;
    Ok(RepoDiff {
        repo: info.toplevel.to_string_lossy().into_owned(),
        common: info.common_dir.to_string_lossy().into_owned(),
        from: ends.from.clone(),
        to,
        live,
        sessions: Vec::new(),
        files,
    })
}
