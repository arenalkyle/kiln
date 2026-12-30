//! Worktrees a turn's commands changed (ADR-0032): the span of a turn in which commands ran,
//! and whether a worktree changed in it, by its HEAD reflog and the file times of what git
//! reports as changed. Runs git; call it off the UI thread.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::Value;

use crate::events::{self, Entry, HookKind, KilnEvent, Record};
use crate::git::{SHORT, clean_path, git};
use crate::shellcmd::{self, Shell};
use crate::time::OffsetDateTime;

/// A file's time may lag the clock that stamped the log line by a few milliseconds, or be
/// rounded by the filesystem.
const SLACK: Duration = Duration::from_secs(1);

/// A turn that ran a command and has not been seen to end.
#[derive(Debug, Clone)]
pub(super) struct Turn {
    /// Its last event.
    last: OffsetDateTime,
    /// The folders commands ran in, each with when its first one started.
    dirs: BTreeMap<PathBuf, OffsetDateTime>,
}

impl Turn {
    pub(super) fn span(&self, to: OffsetDateTime) -> Span {
        Span {
            to,
            dirs: self.dirs.clone(),
        }
    }

    /// The turn up to its last event, for one that was cut off.
    pub(super) fn cut_off(&self) -> Span {
        self.span(self.last)
    }
}

/// A turn's end, and the folders commands ran in, each with when its first one started.
#[derive(Debug)]
pub(super) struct Span {
    pub(super) to: OffsetDateTime,
    pub(super) dirs: BTreeMap<PathBuf, OffsetDateTime>,
}

/// Takes in one log record, and returns the span of the turn it ends.
pub(super) fn take(open: &mut Option<Turn>, rec: &Record) -> Option<Span> {
    let mut ended = None;
    match &rec.entry {
        Entry::Hook(h) => {
            let main = !h.subagent;
            match &h.kind {
                HookKind::PreTool { tool, input } => {
                    let shell = match tool.as_str() {
                        "Bash" => Shell::Posix,
                        "PowerShell" => Shell::PowerShell,
                        _ => {
                            if let Some(turn) = open {
                                turn.last = rec.ts;
                            }
                            return None;
                        }
                    };
                    let turn = open.get_or_insert_with(|| Turn {
                        last: rec.ts,
                        dirs: BTreeMap::new(),
                    });
                    turn.last = rec.ts;
                    let cwd = h.raw.get("cwd").and_then(Value::as_str).unwrap_or("");
                    let command = input.get("command").and_then(Value::as_str);
                    for dir in command_dirs(command.unwrap_or(""), cwd, shell) {
                        turn.dirs.entry(dir).or_insert(rec.ts);
                    }
                    return None;
                }
                HookKind::Stop | HookKind::SessionEnd { .. } if main => {
                    ended = open.take().map(|t| t.span(rec.ts));
                }
                HookKind::ToolFailed {
                    interrupted: true, ..
                } if main => ended = open.take().map(|t| t.span(rec.ts)),
                // A new prompt with the turn still open: it was cut off.
                HookKind::UserPrompt { .. } if main => ended = open.take().map(|t| t.cut_off()),
                _ => {
                    if let Some(turn) = open {
                        turn.last = rec.ts;
                    }
                }
            }
        }
        // Written when Kiln notices the end, which may be long after.
        Entry::Kiln(KilnEvent::SessionEnded { .. }) => ended = open.take().map(|t| t.cut_off()),
        Entry::Kiln(_) => {}
    }
    ended
}

/// The folders the parts of `command` run in: `cwd`, moved by the `cd`s before each part.
fn command_dirs(command: &str, cwd: &str, shell: Shell) -> BTreeSet<PathBuf> {
    let mut dir = crate::digest::resolve(cwd, "");
    let mut dirs = BTreeSet::new();
    for part in shellcmd::parts(command, shell) {
        match crate::digest::folder_change(&part.words) {
            Some(to) => dir = crate::digest::resolve(to, &dir),
            None => {
                dirs.insert(PathBuf::from(&dir));
            }
        }
    }
    dirs.retain(|d| d.is_absolute());
    dirs
}

/// Whether `root` changed within one of the `spans`, each from the first command in `root`: a new HEAD reflog entry, or a changed or
/// untracked file with a time in it that no other log's edit tools wrote. `log` is the
/// Session's own, the others are beside it.
pub(super) fn changed(root: &Path, log: &Path, spans: &[RangeInclusive<OffsetDateTime>]) -> bool {
    head_moved(root, spans) || files_changed(root, log, spans)
}

fn head_moved(root: &Path, spans: &[RangeInclusive<OffsetDateTime>]) -> bool {
    let args = ["log", "-g", "-n", "100", "--date=unix", "--format=%gd"];
    // Fails in a repository without a commit.
    let Ok(out) = git(root, args.iter().chain(&["HEAD", "--"]), &[], SHORT) else {
        return false;
    };
    String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|l| l.split_once('{')?.1.strip_suffix('}')?.parse::<i64>().ok())
        .any(|at| {
            spans
                .iter()
                .any(|s| (s.start().unix_timestamp()..=s.end().unix_timestamp()).contains(&at))
        })
}

fn within(at: SystemTime, span: &RangeInclusive<OffsetDateTime>) -> bool {
    at >= SystemTime::from(*span.start()) - SLACK && at <= SystemTime::from(*span.end()) + SLACK
}

fn files_changed(root: &Path, log: &Path, spans: &[RangeInclusive<OffsetDateTime>]) -> bool {
    let args = [
        "--no-optional-locks",
        "status",
        "--porcelain",
        "-z",
        "--untracked-files=all",
        "--no-renames",
    ];
    let Ok(out) = git(root, args, &[], SHORT) else {
        return false;
    };
    // Each entry is `XY path`. A path ending in `/` is a nested repository, not a file of this
    // one.
    // Each file with what dated it: itself, or a folder for a deleted one.
    let touched: Vec<(PathBuf, PathBuf)> = String::from_utf8_lossy(&out)
        .split('\0')
        .filter_map(|e| e.get(3..))
        .filter(|p| !p.is_empty() && !p.ends_with('/'))
        .filter_map(|p| {
            let file = root.join(p);
            // A deleted file is dated by the nearest folder still there.
            let (by, meta) = file
                .ancestors()
                .take_while(|a| a.starts_with(root))
                .find_map(|a| Some((a.to_path_buf(), a.symlink_metadata().ok()?)))?;
            let at = meta.modified().ok()?;
            spans.iter().any(|s| within(at, s)).then_some((file, by))
        })
        .collect();
    if touched.is_empty() {
        return false;
    }
    let theirs = edited_by_others(log, spans);
    let clean = |path: &Path| clean_path(&path.to_string_lossy());
    touched.iter().any(|(file, by)| {
        // Another's write in a folder dates it too, so it says nothing about a deletion there.
        let theirs_dated = by != file && {
            let by = clean(by);
            theirs.iter().any(|f| f.parent() == Some(by.as_path()))
        };
        !theirs_dated && !theirs.contains(&clean(file))
    })
}

/// The files the edit tools of other logs wrote within the `spans`.
fn edited_by_others(own: &Path, spans: &[RangeInclusive<OffsetDateTime>]) -> HashSet<PathBuf> {
    let mut found = HashSet::new();
    let Some(Ok(dir)) = own.parent().map(std::fs::read_dir) else {
        return found;
    };
    let first = spans
        .iter()
        .map(|s| SystemTime::from(*s.start()) - SLACK)
        .min();
    for entry in dir.flatten() {
        let path = entry.path();
        let other =
            path.file_name() != own.file_name() && path.extension().is_some_and(|x| x == "jsonl");
        // A log not written since the spans began has no edit in them.
        let recent = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|at| Some(at) >= first);
        if !other || !recent {
            continue;
        }
        let Ok(tail) = events::read_from(&path, 0) else {
            continue;
        };
        for rec in &tail.records {
            let Entry::Hook(h) = &rec.entry else {
                continue;
            };
            if spans.iter().any(|s| within(rec.ts.into(), s))
                && let Some(file) = super::worktrees::edited_file(h)
            {
                found.insert(clean_path(&file.to_string_lossy()));
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Git Bash writes a drive as `/c/`; the hook's `cwd` has the Windows form.
    #[test]
    fn a_git_bash_drive_path_is_the_drive_folder() {
        let dirs = |command| command_dirs(command, r"C:\start", Shell::Posix);
        let want = |dir: &str| {
            let mut dirs = BTreeSet::from([PathBuf::from(dir)]);
            // Only Windows calls a drive path absolute.
            dirs.retain(|d| d.is_absolute());
            dirs
        };
        assert_eq!(dirs("cd /c/work/repo && make"), want("C:/work/repo"));
        assert_eq!(dirs("cd '/d/my repo' && make"), want("D:/my repo"));
        assert_eq!(dirs("cd /c && make"), want("C:/"));
    }
}
