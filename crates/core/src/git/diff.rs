//! Diffs between two snapshots: the changed files with line counts, and one file's patch.

use std::path::Path;

use super::{LONG, git_in_dir};
use crate::error::{Error, Result};

/// One changed file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    /// Path in the newer snapshot (the old path for a deletion).
    pub path: String,
    /// The previous path of a rename.
    pub old_path: Option<String>,
    /// `A` added, `M` modified, `D` deleted, `R` renamed.
    pub status: char,
    /// Added lines; `None` for a binary file.
    pub added: Option<u64>,
    pub removed: Option<u64>,
}

impl FileChange {
    pub fn is_binary(&self) -> bool {
        self.added.is_none()
    }
}

/// Added and removed lines over `files` (binary files count as none).
pub fn totals(files: &[FileChange]) -> (u64, u64) {
    files.iter().fold((0, 0), |(a, r), f| {
        (a + f.added.unwrap_or(0), r + f.removed.unwrap_or(0))
    })
}

fn tokens(bytes: &[u8]) -> Vec<String> {
    let mut parts: Vec<String> = bytes
        .split(|b| *b == 0)
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect();
    if parts.last().is_some_and(String::is_empty) {
        parts.pop();
    }
    parts
}

/// `--name-status -z`: `M\0path\0`, `R100\0old\0new\0`.
pub(crate) fn parse_status(bytes: &[u8]) -> Result<Vec<(char, Option<String>, String)>> {
    let toks = tokens(bytes);
    let mut out = Vec::new();
    let mut it = toks.into_iter();
    while let Some(code) = it.next() {
        let first = code.chars().next().unwrap_or('?');
        let bad = || Error::Git(format!("unexpected name-status output near {code:?}"));
        match first {
            'R' | 'C' => {
                let old = it.next().ok_or_else(bad)?;
                let new = it.next().ok_or_else(bad)?;
                out.push(('R', Some(old), new));
            }
            c => {
                let path = it.next().ok_or_else(bad)?;
                let status = match c {
                    'A' => 'A',
                    'D' => 'D',
                    _ => 'M',
                };
                out.push((status, None, path));
            }
        }
    }
    Ok(out)
}

type Count = (Option<u64>, Option<u64>);

/// `--numstat -z`: `1\t2\tpath\0`, and for renames `1\t2\t\0old\0new\0`. Keyed by new path.
pub(crate) fn parse_numstat(bytes: &[u8]) -> Vec<(String, Count)> {
    let toks = tokens(bytes);
    let mut out = Vec::new();
    let mut it = toks.into_iter();
    while let Some(tok) = it.next() {
        let mut f = tok.splitn(3, '\t');
        let (Some(a), Some(r), Some(path)) = (f.next(), f.next(), f.next()) else {
            continue;
        };
        let count = (a.parse().ok(), r.parse().ok());
        if path.is_empty() {
            let _old = it.next();
            if let Some(new) = it.next() {
                out.push((new, count));
            }
        } else {
            out.push((path.to_owned(), count));
        }
    }
    out
}

/// The files that differ between commits `from` and `to` of the repository whose shared git
/// dir is `common`, sorted by path.
pub fn summary(common: &Path, from: &str, to: &str) -> Result<Vec<FileChange>> {
    let run = |mode: &str| {
        git_in_dir(
            common,
            [
                "diff",
                mode,
                "-M",
                "-z",
                "--no-ext-diff",
                "--no-textconv",
                from,
                to,
            ],
            LONG,
        )
    };
    let status = parse_status(&run("--name-status")?)?;
    let counts = parse_numstat(&run("--numstat")?);
    Ok(status
        .into_iter()
        .map(|(status, old_path, path)| {
            let (added, removed) = counts
                .iter()
                .find(|(p, _)| *p == path)
                .map_or((Some(0), Some(0)), |(_, c)| *c);
            FileChange {
                path,
                old_path,
                status,
                added,
                removed,
            }
        })
        .collect())
}

/// Lines of context in a patch meant to be collapsed and expanded by the viewer: effectively
/// the whole file.
pub const FULL_CONTEXT: u32 = 100_000;

/// The unified patch of one changed file (both paths for a rename).
pub fn patch(common: &Path, from: &str, to: &str, change: &FileChange) -> Result<String> {
    patch_with_context(common, from, to, change, None)
}

/// Like [`patch`] with `context` lines around each change (git's default is 3).
pub fn patch_with_context(
    common: &Path,
    from: &str,
    to: &str,
    change: &FileChange,
    context: Option<u32>,
) -> Result<String> {
    let unified = context.map(|n| format!("--unified={n}"));
    let mut args: Vec<&str> = vec!["diff", "-M", "--no-color", "--no-ext-diff", "--no-textconv"];
    if let Some(u) = &unified {
        args.push(u);
    }
    args.extend([from, to, "--"]);
    if let Some(old) = &change.old_path {
        args.push(old);
    }
    args.push(&change.path);
    let out = git_in_dir(common, args, LONG)?;
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// The size in bytes of `path` in commit `commit`; `None` when it is not there.
pub fn blob_size(common: &Path, commit: &str, path: &str) -> Option<u64> {
    let spec = format!("{commit}:{path}");
    let out = git_in_dir(common, ["cat-file", "-s", spec.as_str()], LONG).ok()?;
    String::from_utf8_lossy(&out).trim().parse().ok()
}

/// The change at `path` (new or old path), for `kiln diff --patch <file>`.
pub fn find<'a>(files: &'a [FileChange], path: &str) -> Option<&'a FileChange> {
    let norm = path.replace('\\', "/");
    files
        .iter()
        .find(|f| f.path == norm || f.old_path.as_deref() == Some(norm.as_str()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn name_status_and_numstat_parse_renames() {
        let st = parse_status(b"M\0a.txt\0R100\0old.txt\0new.txt\0A\0n\0D\0gone\0").unwrap();
        assert_eq!(
            st,
            vec![
                ('M', None, "a.txt".to_owned()),
                ('R', Some("old.txt".into()), "new.txt".into()),
                ('A', None, "n".into()),
                ('D', None, "gone".into()),
            ]
        );
        let ns = parse_numstat(b"1\t2\ta.txt\0-\t-\tbin\x000\t0\t\0old\0new\0");
        assert_eq!(ns[0], ("a.txt".into(), (Some(1), Some(2))));
        assert_eq!(ns[1], ("bin".into(), (None, None)));
        assert_eq!(ns[2], ("new".into(), (Some(0), Some(0))));
    }

    #[test]
    fn find_accepts_backslashes_and_old_names() {
        let files = vec![FileChange {
            path: "dir/new.txt".into(),
            old_path: Some("dir/old.txt".into()),
            status: 'R',
            added: Some(0),
            removed: Some(0),
        }];
        assert!(find(&files, r"dir\new.txt").is_some());
        assert!(find(&files, "dir/old.txt").is_some());
        assert!(find(&files, "other").is_none());
    }
}
