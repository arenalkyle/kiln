//! The folders a terminal is working in (17.1), from three sources: the current folder of the
//! shell and its child processes, what the shell reports ([`report`]), and Claude Code hook
//! payloads ([`hook_folders`]). Reading processes takes milliseconds; call it off the UI thread.

mod report;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;
use sysinfo::{Pid, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, UpdateKind};

pub use report::{ReportScanner, is_powershell, powershell_args};

/// Process names that are shells: the current folder follows a chain of these.
const SHELLS: [&str; 9] = [
    "bash",
    "cmd",
    "dash",
    "fish",
    "nu",
    "powershell",
    "pwsh",
    "sh",
    "zsh",
];

pub(crate) fn is_shell(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    SHELLS.contains(&name.strip_suffix(".exe").unwrap_or(&name))
}

/// Programs that run Claude Code from a script: the script, not the program, names it.
const INTERPRETERS: [&str; 6] = ["bash", "bun", "cmd", "dash", "node", "sh"];

/// The file name of a path (either separator) up to its first dot, lower case.
pub(crate) fn stem(path: &str) -> String {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    file.split('.').next().unwrap_or(file).to_ascii_lowercase()
}

/// The script an interpreter runs: its first argument that is not an option (`-x`, or `/c` of
/// cmd.exe).
fn script<'a>(name: &str, cmd: &'a [String]) -> Option<&'a String> {
    if !INTERPRETERS.contains(&stem(name).as_str()) {
        return None;
    }
    cmd.iter()
        .skip(1)
        .find(|a| !(a.starts_with('-') || (a.len() == 2 && a.starts_with('/'))))
}

/// The longest command line shown.
const COMMAND_CHARS: usize = 60;

/// `cmd` as it was typed, near enough: the program without its folders and extension, and an
/// interpreter's script in the interpreter's place (`node npm-cli.js run dev` is `npm run dev`).
///
/// At `Some(p) if p.contains(' ') && !p.contains(['/', …`: A command handed over whole (`sh -c
/// "sleep 5"`), or a title a program gave itself.
fn typed(name: &str, cmd: &[String]) -> String {
    let at = script(name, cmd).and_then(|s| cmd.iter().position(|a| a == s));
    let at = at.unwrap_or(0);
    let program = match cmd.get(at) {
        Some(p) if p.contains(' ') && !p.contains(['/', '\\']) => p.clone(),
        Some(p) => stem(p).trim_end_matches("-cli").to_owned(),
        None => stem(name),
    };
    let line = std::iter::once(program)
        .chain(cmd.iter().skip(at + 1).cloned())
        .collect::<Vec<_>>()
        .join(" ");
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(COMMAND_CHARS) {
        Some((end, _)) => format!("{}\u{2026}", &line[..end]),
        None => line,
    }
}

/// Whether a process is the program whose [`stem`] is `wanted`, itself or as the script of an
/// interpreter.
pub(crate) fn runs_program(name: &str, cmd: &[String], wanted: &str) -> bool {
    let program = cmd.first().map(String::as_str).unwrap_or_default();
    stem(name) == wanted
        || stem(program) == wanted
        || script(name, cmd).is_some_and(|s| stem(s) == wanted)
}

/// Whether a process is Claude Code, from its name and command line: the native program (also
/// when the file it runs from is a version number, as on macOS), or a script run by `node` or
/// a shell (the npm package).
fn is_claude_process(name: &str, cmd: &[String]) -> bool {
    runs_program(name, cmd, "claude")
        || script(name, cmd)
            .is_some_and(|s| s.replace('\\', "/").contains("/@anthropic-ai/claude-code/"))
}

/// One process of a terminal's tree, the shell itself first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Proc {
    pub(crate) pid: u32,
    /// Seconds since the Unix epoch; with `pid`, what tells one process from another.
    pub(crate) start: u64,
    pub(crate) name: String,
    pub(crate) cmd: Vec<String>,
    pub(crate) claude: bool,
    pub(crate) shell: bool,
    /// Index of the parent within the tree.
    pub(crate) parent: Option<usize>,
    pub(crate) cwd: Option<PathBuf>,
}

/// What is known about one terminal's folders at one moment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folders {
    /// Where the user would say the terminal is.
    pub current: Option<PathBuf>,
    /// Every folder the terminal's processes are in, `current` included.
    pub all: Vec<PathBuf>,
}

/// At `let mut leaf = 0;`: The newest shell nested in the terminal's shell, if any.
///
/// At `let own = if powershell`: PowerShell's process folder is stale after `Set-Location`; its
/// report is not. Other shells move their process, and a report may be left over from a program
/// that exited.
fn folders_of(tree: &[Proc], reported: Option<PathBuf>, powershell: bool) -> Folders {
    let mut leaf = 0;
    for (i, p) in tree.iter().enumerate().skip(1) {
        if p.shell && p.parent == Some(leaf) {
            leaf = i;
        }
    }
    let root = tree.first().and_then(|p| p.cwd.clone());
    let own = if powershell {
        reported.or(root)
    } else {
        root.or(reported)
    };
    let current = if leaf == 0 {
        own.clone()
    } else {
        tree[leaf].cwd.clone().or_else(|| own.clone())
    };
    let mut all: Vec<PathBuf> = Vec::new();
    let children = tree.iter().skip(1).filter_map(|p| p.cwd.clone());
    for dir in own.into_iter().chain(children) {
        if !all.contains(&dir) {
            all.push(dir);
        }
    }
    Folders { current, all }
}

/// The processes of one tree, each with its parent's index.
type Members = Vec<(Pid, Option<usize>)>;

/// A snapshot of the process trees under some root processes.
#[derive(Debug, Default)]
pub struct ProcessTable {
    trees: HashMap<u32, Vec<Proc>>,
}

impl ProcessTable {
    /// Reads the trees under `roots` (the terminals' shells).
    ///
    /// At `&& system`: A reused ID must not adopt an older process (Windows keeps the dead one).
    ///
    /// At `let mut members: Vec<(u32, Members)> = Vec::new();`: Breadth first, so a parent comes
    /// before its children.
    pub fn read(roots: &[u32]) -> Self {
        let mut system = System::new();
        system.refresh_processes_specifics(ProcessesToUpdate::All, ProcessRefreshKind::new());
        let mut children: HashMap<Pid, Vec<Pid>> = HashMap::new();
        for (pid, p) in system.processes() {
            if let Some(parent) = p.parent()
                && p.thread_kind().is_none()
                && p.status() != ProcessStatus::Zombie
                && system
                    .process(parent)
                    .is_some_and(|up| up.start_time() <= p.start_time())
            {
                children.entry(parent).or_default().push(*pid);
            }
        }
        for list in children.values_mut() {
            list.sort_by_key(|p| (system.process(*p).map(|p| p.start_time()), *p));
        }

        let mut members: Vec<(u32, Members)> = Vec::new();
        for &root in roots {
            let pid = Pid::from_u32(root);
            if system
                .process(pid)
                .is_none_or(|p| p.status() == ProcessStatus::Zombie)
            {
                continue;
            }
            let mut list = vec![(pid, None)];
            let mut next = 0;
            while next < list.len() {
                for &child in children.get(&list[next].0).into_iter().flatten() {
                    if list.iter().all(|(p, _)| *p != child) {
                        list.push((child, Some(next)));
                    }
                }
                next += 1;
            }
            members.push((root, list));
        }

        let wanted: Vec<Pid> = members
            .iter()
            .flat_map(|(_, l)| l.iter().map(|(p, _)| *p))
            .collect();
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&wanted),
            ProcessRefreshKind::new()
                .with_cwd(UpdateKind::Always)
                .with_cmd(UpdateKind::Always),
        );
        let trees = members
            .into_iter()
            .map(|(root, list)| {
                let tree = list
                    .into_iter()
                    .map(|(pid, parent)| {
                        let p = system.process(pid);
                        let cmd: Vec<String> = p
                            .map(|p| p.cmd())
                            .unwrap_or_default()
                            .iter()
                            .map(|a| a.to_string_lossy().into_owned())
                            .collect();
                        let name = p
                            .map(|p| p.name().to_string_lossy().into_owned())
                            .unwrap_or_default();
                        Proc {
                            pid: pid.as_u32(),
                            start: p.map_or(0, |p| p.start_time()),
                            claude: is_claude_process(&name, &cmd),
                            shell: is_shell(&name),
                            name,
                            cmd,
                            parent,
                            cwd: p.and_then(|p| p.cwd()).map(Path::to_path_buf),
                        }
                    })
                    .collect();
                (root, tree)
            })
            .collect();
        Self { trees }
    }

    /// The tree under `root`, `root` first and every parent before its children; empty when
    /// `root` is not running.
    pub(crate) fn tree(&self, root: u32) -> &[Proc] {
        self.trees.get(&root).map_or(&[], Vec::as_slice)
    }

    /// Whether Claude Code runs in the terminal whose process is `root`, at any depth.
    pub fn has_claude(&self, root: u32) -> bool {
        self.trees
            .get(&root)
            .is_some_and(|tree| tree.iter().any(|p| p.claude))
    }

    /// The direct children of `root`.
    pub fn children(&self, root: u32) -> Vec<u32> {
        let tree = self.trees.get(&root).map_or(&[][..], Vec::as_slice);
        tree.iter()
            .filter(|p| p.parent == Some(0))
            .map(|p| p.pid)
            .collect()
    }

    /// The command line of the first direct child of `root`, as a person would type it.
    pub fn command_line(&self, root: u32) -> Option<String> {
        let child = self.tree(root).iter().find(|p| p.parent == Some(0))?;
        Some(typed(&child.name, &child.cmd))
    }

    /// The folders of the terminal whose shell is `root`. `reported` is the shell's last
    /// report, `powershell` whether that shell is PowerShell.
    pub fn folders(&self, root: u32, reported: Option<PathBuf>, powershell: bool) -> Folders {
        let tree = self.trees.get(&root).map_or(&[][..], Vec::as_slice);
        folders_of(tree, reported, powershell)
    }
}

/// The folders a Claude Code hook payload names: the agent's current folder, and the folder of
/// a file its tool works on. This is how an agent that `cd`s between commands is followed.
///
/// At `let dir = dir.and_then(|d| d.ancestors().find(|a| …`: A file about to be written may sit in
/// folders that do not exist yet.
pub fn hook_folders(raw: &Value) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let text = |v: &Value| v.as_str().map(PathBuf::from).filter(|p| p.is_absolute());
    out.extend(raw.get("cwd").and_then(text));
    if let Some(input) = raw.get("tool_input") {
        for key in ["file_path", "notebook_path"] {
            let dir = input.get(key).and_then(text);
            let dir = dir.as_deref().and_then(Path::parent);
            let dir = dir.and_then(|d| d.ancestors().find(|a| a.is_dir()));
            out.extend(dir.map(Path::to_path_buf));
        }
    }
    out.dedup();
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    fn proc(shell: bool, parent: Option<usize>, cwd: &str) -> Proc {
        Proc {
            pid: 0,
            claude: false,
            shell,
            parent,
            cwd: Some(cwd.into()),
            ..Proc::default()
        }
    }

    #[test]
    fn a_command_reads_as_it_was_typed() {
        let typed = |cmd: &[&str]| {
            let cmd: Vec<String> = cmd.iter().map(|a| (*a).to_owned()).collect();
            super::typed(&cmd[0], &cmd)
        };
        assert_eq!(
            typed(&["node", "/x/npm-cli.js", "run", "dev"]),
            "npm run dev"
        );
        assert_eq!(
            typed(&["cmd.exe", "/c", "npm.cmd", "run", "dev"]),
            "npm run dev"
        );
        assert_eq!(typed(&["/usr/bin/sleep", "30"]), "sleep 30");
        assert_eq!(typed(&["sh", "-c", "sleep 5"]), "sleep 5");
        assert_eq!(typed(&["npm run dev"]), "npm run dev");
        assert!(typed(&["x", &"a".repeat(100)]).ends_with('\u{2026}'));
    }

    /// At `assert!(is("claude.exe", …`: Native: Windows, Linux, and macOS where the program file is
    /// a version number.
    ///
    /// At `let cli = …`: The npm package, and a script run by a shell.
    ///
    /// At `assert!(!is("node", &["node", "server.js", …`: Not Claude: a mention of it is not
    /// running it.
    #[test]
    fn claude_is_known_by_its_process_not_by_a_title() {
        let is = |name: &str, cmd: &[&str]| {
            let cmd: Vec<String> = cmd.iter().map(|a| (*a).to_owned()).collect();
            is_claude_process(name, &cmd)
        };
        assert!(is("claude.exe", &[r"C:\Users\a\.local\bin\claude.exe"]));
        assert!(is("claude", &["claude", "--settings", "x"]));
        assert!(is("2.1.7", &["claude"]));
        let cli = r"C:\npm\node_modules\@anthropic-ai\claude-code\cli.js";
        assert!(is("node.exe", &["node", cli]));
        assert!(is(
            "node",
            &["node", "--no-warnings", "/usr/local/bin/claude"]
        ));
        assert!(is("sh", &["/bin/sh", "/tmp/x/claude"]));
        assert!(is("cmd.exe", &["cmd.exe", "/c", r"C:\npm\claude.cmd"]));
        assert!(!is("node", &["node", "server.js", "claude"]));
        assert!(!is("vim", &["vim", "claude"]));
        assert!(!is("claude-fake", &["claude-fake"]));
        assert!(!is("pwsh.exe", &["pwsh.exe", "-NoLogo"]));
    }

    #[test]
    fn powershell_prefers_its_report_and_others_their_process() {
        let tree = [proc(true, None, "/start")];
        let report = Some(PathBuf::from("/moved"));
        let ps = folders_of(&tree, report.clone(), true);
        assert_eq!(ps.current, report);
        assert_eq!(ps.all, vec![PathBuf::from("/moved")]);
        let sh = folders_of(&tree, report, false);
        assert_eq!(sh.current, Some("/start".into()));
    }

    #[test]
    fn current_follows_nested_shells_but_not_programs() {
        let tree = [
            proc(true, None, "/a"),
            proc(true, Some(0), "/b"),
            proc(false, Some(1), "/c"),
            proc(true, Some(2), "/d"),
        ];
        let got = folders_of(&tree, None, false);
        assert_eq!(got.current, Some("/b".into()));
        assert_eq!(got.all.len(), 4, "tool shells under an agent count too");
    }

    #[test]
    fn hook_payloads_name_the_agent_folder_and_the_file_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let cwd = tmp.path().join("one");
        let file = tmp.path().join("two/new/file.rs");
        std::fs::create_dir_all(tmp.path().join("two")).unwrap();
        let raw = json!({"cwd": cwd, "tool_input": {"file_path": file}});
        assert_eq!(hook_folders(&raw), vec![cwd, tmp.path().join("two")]);
        assert!(hook_folders(&json!({"cwd": "relative"})).is_empty());
    }
}
