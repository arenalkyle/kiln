//! The file list and fuzzy filter behind quick-open. Listing runs `git` or walks the folder,
//! within bounds: call [`list`] off the UI thread.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub const MAX_FILES: usize = 20_000;
const GIT_LIMIT: Duration = Duration::from_secs(5);
const WALK_LIMIT: Duration = Duration::from_secs(3);
const WALK_DEPTH: usize = 12;
/// Folders a walk outside a repository does not enter.
const SKIP: &[&str] = &[".git", "node_modules", "target", ".venv", "__pycache__"];

#[derive(Debug, Clone, Default)]
pub struct Listing {
    pub root: PathBuf,
    /// Relative to `root`, with `/`.
    pub files: Vec<String>,
    /// A bound was hit: there are more files than these.
    pub truncated: bool,
}

/// The files under `root`: what `git` tracks or would add when it is in a repository, else
/// what a bounded walk finds.
pub fn list(root: &Path) -> Listing {
    git_files(root).unwrap_or_else(|| walk(root, MAX_FILES))
}

/// At `cmd.creation_flags(0x0800_0000);`: CREATE_NO_WINDOW
///
/// At `files.dedup();`: A conflicted file is listed once per stage.
fn git_files(root: &Path) -> Option<Listing> {
    let mut cmd = Command::new("git");
    cmd.args([
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
    ])
    .current_dir(root)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().ok()?;
    let out = child.stdout.take()?;
    let (tx, rx) = mpsc::sync_channel::<String>(1024);
    std::thread::spawn(move || {
        for part in BufReader::new(out).split(0) {
            let Ok(part) = part else { break };
            if tx
                .send(String::from_utf8_lossy(&part).into_owned())
                .is_err()
            {
                break;
            }
        }
    });
    let deadline = Instant::now() + GIT_LIMIT;
    let mut files: Vec<String> = Vec::new();
    let mut truncated = false;
    loop {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(f) if files.len() < MAX_FILES => files.push(f),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            _ => {
                truncated = true;
                let _ = child.kill();
                break;
            }
        }
    }
    drop(rx);
    let ok = child.wait().is_ok_and(|s| s.success());
    if !ok && !truncated {
        return None;
    }
    files.dedup();
    Some(Listing {
        root: root.to_path_buf(),
        files,
        truncated,
    })
}

/// Breadth first, so the shallow files are there when a bound is hit.
///
/// At `let Ok(kind) = e.file_type() else { continue };`: Symlinks are neither: they are not
/// followed.
fn walk(root: &Path, max: usize) -> Listing {
    let deadline = Instant::now() + WALK_LIMIT;
    let mut files = Vec::new();
    let mut truncated = false;
    let mut queue = VecDeque::from([(root.to_path_buf(), String::new(), 0)]);
    let mut seen = 0usize;
    'walk: while let Some((dir, prefix, depth)) = queue.pop_front() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut listed = entries.flatten();
        let cap = max.saturating_mul(2).max(256);
        let mut entries: Vec<_> = listed.by_ref().take(cap).collect();
        if listed.next().is_some() {
            truncated = true;
        }
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for e in entries {
            seen += 1;
            if files.len() >= max || seen >= max * 4 || Instant::now() >= deadline {
                truncated = true;
                break 'walk;
            }
            let Ok(kind) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            if kind.is_file() {
                files.push(format!("{prefix}{name}"));
            } else if kind.is_dir() && !SKIP.contains(&name.as_str()) {
                if depth + 1 < WALK_DEPTH {
                    queue.push_back((e.path(), format!("{prefix}{name}/"), depth + 1));
                } else {
                    truncated = true;
                }
            }
        }
    }
    Listing {
        root: root.to_path_buf(),
        files,
        truncated,
    }
}

/// How well `query` (lower case) matches `path` as a subsequence; higher is better.
///
/// At `let attempt = |from: usize|`: Greedy from the file name first, so `main` prefers `x/main.rs`
/// over `m/a/i/n`.
fn score(path: &str, query: &[char]) -> Option<i64> {
    let chars: Vec<char> = path.chars().collect();
    let name = chars.iter().rposition(|&c| c == '/').map_or(0, |i| i + 1);
    let attempt = |from: usize| {
        let mut at = from;
        let mut total = 0i64;
        let mut last = None;
        for &q in query {
            let i = at
                + chars[at..]
                    .iter()
                    .position(|c| c.to_ascii_lowercase() == q)?;
            total += 1;
            if last == Some(i.wrapping_sub(1)) {
                total += 6;
            }
            if i == 0 || matches!(chars[i - 1], '/' | '_' | '-' | '.' | ' ') {
                total += 4;
            }
            if i >= name {
                total += 2;
            }
            last = Some(i);
            at = i + 1;
        }
        Some(total)
    };
    let best = attempt(name).map(|s| s + 8).max(attempt(0))?;
    Some(best * 16 - chars.len() as i64)
}

/// Indices into `files` of the best `limit` matches. An empty query lists shallow files first.
pub fn filter(files: &[String], query: &str, limit: usize) -> Vec<usize> {
    let query: Vec<char> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| {
            if c == '\\' {
                '/'
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect();
    let mut found: Vec<(i64, usize)> = files
        .iter()
        .enumerate()
        .filter_map(|(i, f)| {
            if query.is_empty() {
                Some((-(f.matches('/').count() as i64), i))
            } else {
                score(f, &query).map(|s| (s, i))
            }
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| files[a.1].cmp(&files[b.1])));
    found.into_iter().take(limit).map(|(_, i)| i).collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn top(files: &[&str], q: &str) -> Vec<String> {
        let files: Vec<String> = files.iter().map(|s| (*s).to_owned()).collect();
        filter(&files, q, 10)
            .into_iter()
            .map(|i| files[i].clone())
            .collect()
    }

    #[test]
    fn file_names_beat_scattered_letters() {
        let files = ["m/a/i/n.txt", "src/main.rs", "src/domain.rs"];
        assert_eq!(top(&files, "main")[0], "src/main.rs");
        assert_eq!(top(&files, "SrcMa")[0], "src/main.rs");
        assert_eq!(top(&files, r"src\do"), ["src/domain.rs"]);
        assert!(top(&files, "zzz").is_empty());
    }

    #[test]
    fn an_empty_query_lists_shallow_files_first() {
        assert_eq!(top(&["a/b/c", "z", "a/b"], ""), ["z", "a/b", "a/b/c"]);
        assert_eq!(filter(&["a".into(), "b".into()], "", 1), [0]);
    }

    fn touch(root: &Path, rel: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "").unwrap();
    }

    #[test]
    fn a_walk_skips_build_folders_and_is_bounded() {
        let dir = tempfile::tempdir().unwrap();
        for f in ["b.txt", "src/a.rs", "target/x", "node_modules/y"] {
            touch(dir.path(), f);
        }
        let all = walk(dir.path(), 100);
        assert_eq!(all.files, ["b.txt", "src/a.rs"]);
        assert!(!all.truncated);
        let one = walk(dir.path(), 1);
        assert_eq!((one.files.len(), one.truncated), (1, true));
    }

    /// At `assert_eq!(list(&dir.path().join("sub")).files, …`: Only what is under the folder,
    /// relative to it.
    #[test]
    fn a_repository_leaves_out_what_git_ignores() {
        let dir = tempfile::tempdir().unwrap();
        let init = Command::new("git")
            .args(["init", "-q"])
            .current_dir(dir.path())
            .status();
        if !init.is_ok_and(|s| s.success()) {
            eprintln!("skipping: git is not available");
            return;
        }
        for f in ["kept.rs", "sub/also.rs", "ignored.log"] {
            touch(dir.path(), f);
        }
        std::fs::write(dir.path().join(".gitignore"), "*.log\n").unwrap();
        let mut files = list(dir.path()).files;
        files.sort();
        assert_eq!(files, [".gitignore", "kept.rs", "sub/also.rs"]);
        assert_eq!(list(&dir.path().join("sub")).files, ["also.rs"]);
    }
}
