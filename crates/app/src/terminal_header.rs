//! What the small header above a terminal shows (15.2): the shell's folder, its git branch and,
//! for a Ticket or External ticket Session, whether it has a Working Doc. [`HeaderJob`] reads
//! processes, files and git, so it runs off the UI thread.

use std::collections::HashMap;
use std::path::{Component, MAIN_SEPARATOR_STR, Path, PathBuf};
use std::time::{Duration, Instant};

use kiln_core::Workspace;
use kiln_core::folders::ProcessTable;
use kiln_core::gitinfo::probe;
use kiln_core::terminal::{TerminalHandle, TerminalId};
use kiln_core::ticket::Ticket;
use kiln_core::workdoc::{self, DocKind, WorkingDoc};

use crate::terminal_area::DocTarget;

/// How often the headers are read.
pub const HEADER_EVERY: Duration = Duration::from_millis(1500);
/// How long a folder's branch is kept before git is asked again.
const BRANCH_TTL: Duration = Duration::from_secs(4);
/// Folders deeper than this have their middle left out.
const FOLDER_NAMES: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Header {
    pub folder: Option<PathBuf>,
    /// `None` outside a repository and on a detached HEAD.
    pub branch: Option<String>,
    pub has_doc: bool,
    /// The Working Doc when it is HTML: it opens rendered, so its source is offered too.
    pub html_doc: Option<PathBuf>,
    /// Claude Code runs in the terminal, however it was started.
    pub claude: bool,
}

/// The branch of each folder asked about, and when.
pub type Branches = HashMap<PathBuf, (Option<String>, Instant)>;

/// One run, copied out of the hub.
pub struct HeaderJob {
    pub ws: Workspace,
    pub terminals: Vec<(TerminalId, TerminalHandle)>,
    /// The terminals whose Session may have a Working Doc.
    pub docs: HashMap<TerminalId, DocTarget>,
    pub branches: Branches,
}

impl HeaderJob {
    pub fn run(mut self) -> (HashMap<TerminalId, Header>, Branches) {
        let pids: Vec<u32> = self
            .terminals
            .iter()
            .filter_map(|(_, t)| t.live_pid())
            .collect();
        let table = ProcessTable::read(&pids);
        let now = Instant::now();
        let mut headers = HashMap::new();
        let mut used = Branches::new();
        for (id, terminal) in &self.terminals {
            let folder = terminal
                .folders_in(&table)
                .current
                .or_else(|| terminal.spec().cwd.clone());
            let branch = folder.as_ref().and_then(|f| {
                let (branch, at) = self
                    .branches
                    .remove(f)
                    .filter(|(_, at)| now.duration_since(*at) <= BRANCH_TTL)
                    .or_else(|| used.get(f).cloned())
                    .unwrap_or_else(|| (probe(f).branch, now));
                used.insert(f.clone(), (branch.clone(), at));
                branch
            });
            let doc = self.docs.get(id).and_then(|t| found_doc(&self.ws, t));
            headers.insert(
                *id,
                Header {
                    claude: terminal.live_pid().is_some_and(|p| table.has_claude(p)),
                    folder,
                    branch,
                    has_doc: doc.is_some(),
                    html_doc: match doc {
                        Some(WorkingDoc::File {
                            path,
                            kind: DocKind::Html,
                        }) => Some(path),
                        _ => None,
                    },
                },
            );
        }
        (headers, used)
    }
}

fn found_doc(ws: &Workspace, target: &DocTarget) -> Option<WorkingDoc> {
    let doc = match target {
        DocTarget::Ticket(id) => Ticket::read(&ws.tickets_dir().join(format!("{id}.md")))
            .ok()
            .and_then(|t| workdoc::resolve_for_ticket(ws, &t)),
        DocTarget::External(id) => workdoc::resolve_for_external(ws, id),
    };
    doc.filter(|d| match d {
        WorkingDoc::File { path, .. } => path.is_file(),
        WorkingDoc::Url(_) => true,
    })
}

/// `folder` as the header writes it: the home folder is `~`, and a deep path keeps its first and
/// last two names.
pub fn short_folder(folder: &Path, home: Option<&Path>) -> String {
    let under_home = home
        .filter(|h| !h.as_os_str().is_empty())
        .and_then(|h| folder.strip_prefix(h).ok());
    let mut head = String::new();
    if under_home.is_some() {
        head.push('~');
    }
    let mut names = Vec::new();
    for part in under_home.unwrap_or(folder).components() {
        match part {
            Component::Prefix(p) => head.push_str(&p.as_os_str().to_string_lossy()),
            Component::RootDir => head.push_str(MAIN_SEPARATOR_STR),
            other => names.push(other.as_os_str().to_string_lossy().into_owned()),
        }
    }
    if names.len() > FOLDER_NAMES {
        names.splice(1..names.len() - 2, ["\u{2026}".to_owned()]);
    }
    let rest = names.join(MAIN_SEPARATOR_STR);
    if head.is_empty() || rest.is_empty() || head.ends_with(MAIN_SEPARATOR_STR) {
        head + &rest
    } else {
        head + MAIN_SEPARATOR_STR + &rest
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(text: &str) -> PathBuf {
        PathBuf::from(text.replace('/', MAIN_SEPARATOR_STR))
    }

    fn short(folder: &str, home: &str) -> String {
        short_folder(&path(folder), Some(&path(home))).replace(MAIN_SEPARATOR_STR, "/")
    }

    #[test]
    fn folders_are_shortened() {
        assert_eq!(short("/home/me", "/home/me"), "~");
        assert_eq!(short("/home/me/code", "/home/me"), "~/code");
        assert_eq!(short("/home/me/a/b/c", "/home/me"), "~/a/b/c");
        assert_eq!(short("/home/me/a/b/c/d/e", "/home/me"), "~/a/\u{2026}/d/e");
        assert_eq!(short("/srv/a/b/c/d", "/home/me"), "/srv/\u{2026}/c/d");
        assert_eq!(short("/", "/home/me"), "/");
        // Another user's folder that only starts with the same letters.
        assert_eq!(short("/home/meg", "/home/me"), "/home/meg");
    }

    #[cfg(windows)]
    #[test]
    fn a_drive_is_kept() {
        assert_eq!(short("C:/a/b/c/d", "C:/Users/me"), "C:/a/\u{2026}/c/d");
        assert_eq!(short("D:/", "C:/Users/me"), "D:/");
    }
}
