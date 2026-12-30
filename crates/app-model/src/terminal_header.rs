//! What is read about each terminal (15.2): the shell's folder and git branch, shown on the line
//! above it, and,
//! for a Ticket or External ticket Session, whether it has a Working Doc. [`HeaderJob`] reads
//! processes, files and git, so it runs off the UI thread.

use std::collections::HashMap;
use std::path::{Component, MAIN_SEPARATOR_STR, Path, PathBuf};
use std::time::{Duration, Instant};

use kiln_core::Workspace;
use kiln_core::folders::ProcessTable;
use kiln_core::gitinfo::probe;
use kiln_core::plan::Plan;
use kiln_core::terminal::{TerminalHandle, TerminalId};
use kiln_core::ticket::Ticket;
use kiln_core::workdoc::{self, DocKind, WorkingDoc};

/// The height of the line above a terminal.
pub const PLACE_LINE: f32 = 20.0;
/// How often the headers are read.
pub const HEADER_EVERY: Duration = Duration::from_millis(1500);
/// How long a folder's branch is kept before git is asked again.
const BRANCH_TTL: Duration = Duration::from_secs(4);
/// Folders deeper than this have their middle left out.
const FOLDER_NAMES: usize = 3;

/// What a Working Doc belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocTarget {
    Ticket(String),
    External(String),
}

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
    /// The shell has a child process.
    pub child: bool,
    /// That child's command line.
    pub command: Option<String>,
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
                    child: terminal
                        .live_pid()
                        .is_some_and(|p| !table.children(p).is_empty()),
                    command: terminal.live_pid().and_then(|p| table.command_line(p)),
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

/// The quiet line above a terminal (P4.2.2): its folder, its branch, then the plan marker.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlaceLine {
    pub folder: Option<String>,
    pub branch: Option<String>,
    /// The folder's full path.
    pub tooltip: Option<String>,
    /// The Session's plan marker (ADR-0033).
    pub plan: Option<String>,
}

impl PlaceLine {
    pub fn with_plan(mut self, plan: Option<&Plan>) -> Self {
        self.plan = plan.map(Plan::marker);
        self
    }
}

/// Empty until the folder is known: the line is there all the same.
pub fn place_line(header: Option<&Header>, home: Option<&Path>) -> PlaceLine {
    let Some((header, folder)) = header.and_then(|h| Some((h, h.folder.as_deref()?))) else {
        return PlaceLine::default();
    };
    PlaceLine {
        folder: Some(short_folder(folder, home)),
        branch: header.branch.as_ref().map(|b| format!("\u{2387} {b}")),
        tooltip: Some(folder.display().to_string()),
        plan: None,
    }
}

/// `folder` as the line writes it: the home folder is `~`, and a deep path keeps its first and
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

    #[test]
    fn the_line_carries_the_three_marker_texts() {
        let list = |lines: &str| {
            kiln_core::ticket::criteria(&format!("## Acceptance criteria\n{lines}\n"))
        };
        let phase = |ticked: usize| kiln_core::plan::Phase {
            id: "kiln-1.1".parse().expect("an id"),
            title: "One".into(),
            path: "kiln-1.1.md".into(),
            state: kiln_core::ticket::State::Done,
            unreadable: false,
            criteria: list(&["- [x] c\n".repeat(ticked), "- [ ] c\n".repeat(5 - ticked)].concat()),
        };
        let mut plan = Plan {
            id: "kiln-1".parse().expect("an id"),
            title: "Big".into(),
            path: "kiln-1.md".into(),
            criteria: Vec::new(),
            phases: vec![phase(2); 8],
            current: Some(2),
        };
        let text = |plan: &Plan| PlaceLine::default().with_plan(Some(plan)).plan;
        assert_eq!(text(&plan).as_deref(), Some("Phase 3 of 8 \u{b7} 2 of 5"));
        plan.current = Some(7);
        for p in &mut plan.phases {
            p.criteria.clear();
        }
        assert_eq!(text(&plan).as_deref(), Some("Phase 8 of 8"));
        plan.phases.clear();
        plan.current = None;
        plan.criteria = phase(2).criteria;
        assert_eq!(text(&plan).as_deref(), Some("2 of 5"));
        assert_eq!(PlaceLine::default().with_plan(None).plan, None);
    }

    fn path(text: &str) -> PathBuf {
        PathBuf::from(text.replace('/', MAIN_SEPARATOR_STR))
    }

    fn short(folder: &str, home: &str) -> String {
        short_folder(&path(folder), Some(&path(home))).replace(MAIN_SEPARATOR_STR, "/")
    }

    #[test]
    fn the_line_has_folder_and_branch_once_known() {
        assert_eq!(place_line(None, None), PlaceLine::default());
        assert_eq!(
            place_line(Some(&Header::default()), None),
            PlaceLine::default()
        );
        let folder = path("/srv/a/b/c/d");
        let header = Header {
            folder: Some(folder.clone()),
            branch: Some("main".to_owned()),
            ..Header::default()
        };
        let line = place_line(Some(&header), None);
        assert_eq!(line.folder, Some(short_folder(&folder, None)));
        assert_eq!(line.branch.as_deref(), Some("\u{2387} main"));
        assert_eq!(line.tooltip, Some(folder.display().to_string()));
    }

    /// At `assert_eq!(short("/home/meg", "/home/me"), …`: Another user's folder that only starts
    /// with the same letters.
    #[test]
    fn folders_are_shortened() {
        assert_eq!(short("/home/me", "/home/me"), "~");
        assert_eq!(short("/home/me/code", "/home/me"), "~/code");
        assert_eq!(short("/home/me/a/b/c", "/home/me"), "~/a/b/c");
        assert_eq!(short("/home/me/a/b/c/d/e", "/home/me"), "~/a/\u{2026}/d/e");
        assert_eq!(short("/srv/a/b/c/d", "/home/me"), "/srv/\u{2026}/c/d");
        assert_eq!(short("/", "/home/me"), "/");
        assert_eq!(short("/home/meg", "/home/me"), "/home/meg");
    }

    #[cfg(windows)]
    #[test]
    fn a_drive_is_kept() {
        assert_eq!(short("C:/a/b/c/d", "C:/Users/me"), "C:/a/\u{2026}/c/d");
        assert_eq!(short("D:/", "C:/Users/me"), "D:/");
    }
}
