//! What Sessions left running (38.1): the processes under each terminal's shell that are
//! neither the shell, the agent, nor something the agent runs for itself, their listening TCP
//! ports, and [`stop`]. Nothing is stored: what was seen is remembered while Kiln runs, so a
//! process that outlives its terminal stays listed. Every call reads the process list and may
//! start a program: call them off the UI thread.

mod ports;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

use crate::folders::{Proc, ProcessTable, runs_program, stem};
use crate::terminal::{TerminalId, TerminalService};
use crate::{Error, Result};

/// A process younger than this is not listed yet.
const MIN_AGE: Duration = Duration::from_secs(10);
/// The ports are read at most this often.
const PORTS_EVERY: Duration = Duration::from_secs(5);
/// How long a process has to end by itself before it is ended hard.
const GRACE: Duration = Duration::from_secs(3);

/// Helpers of the system and of Kiln that are never worth listing.
const UNLISTED: [&str; 3] = ["conhost", "kiln-hook", "openconsole"];

/// What the command line of a shell that runs one of Claude Code's tool calls contains: the
/// Bash tool sources a shell snapshot, the PowerShell tool runs its launcher script. Hooks,
/// the statusline and MCP servers have neither.
const TOOL_SHELL: [&str; 3] = [
    "shell-snapshots",
    "CLAUDE_CODE_SHELL_LAUNCHER_SCRIPT",
    "__claudeCodeScript",
];

/// A process's ID and start time: a reused ID has another start time.
type Key = (u32, u64);

/// One thing left running: a process and everything under it. Only [`ProcessWatch`] makes
/// these, so [`stop`] can only reach what was seen under a terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Left {
    /// The terminal it was started in; the app knows its Session number.
    pub terminal: TerminalId,
    /// That terminal's shell is gone.
    pub closed: bool,
    pub pid: u32,
    /// The topmost process's command line.
    pub command: String,
    pub folder: Option<PathBuf>,
    pub started: SystemTime,
    /// Listening TCP ports of the tree; empty while ports are not shown.
    pub ports: Vec<u16>,
    /// The tree, the topmost process first.
    members: Vec<Key>,
    /// The [`stem`] of the agent's program, which [`stop`] never ends.
    agent: Option<String>,
}

/// How a process stands to the agent.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    /// The shell, a shell nested in it, or a script that runs the agent: what it runs counts.
    Shell,
    /// The agent, or the programs it is started through.
    Agent,
    /// A shell running a tool call of the agent: what it runs counts.
    Tool,
    /// Left running: listed, with everything under it.
    Left,
    /// The agent's own (hooks, statusline, MCP servers, its browser) and what is under that.
    Own,
}

fn is_tool_shell(p: &Proc) -> bool {
    p.shell
        && p.cmd
            .iter()
            .any(|a| TOOL_SHELL.iter().any(|mark| a.contains(mark)))
}

/// A shell waiting for input: all its arguments are options.
fn is_interactive_shell(p: &Proc) -> bool {
    p.shell
        && p.cmd.iter().skip(1).all(|a| {
            let runs = a.eq_ignore_ascii_case("/c") || a.eq_ignore_ascii_case("-c");
            !runs && (a.starts_with('-') || (a.len() == 2 && a.starts_with('/')))
        })
}

/// The role of every process of `tree` (parents first). `top` is that of its first process:
/// `Shell` for a terminal's program, `Left` for a remembered process.
///
/// At `let mut holds = is_agent.clone();`: Whether the agent is at or under each process: ending
/// such a process would end it.
fn roles(tree: &[Proc], top: Role, agent: Option<&str>) -> Vec<Role> {
    let is_agent: Vec<bool> = tree
        .iter()
        .map(|p| p.claude || agent.is_some_and(|a| runs_program(&p.name, &p.cmd, a)))
        .collect();
    let mut holds = is_agent.clone();
    for i in (1..tree.len()).rev() {
        if let Some(parent) = tree[i].parent
            && holds[i]
        {
            holds[parent] = true;
        }
    }
    let mut out: Vec<Role> = Vec::with_capacity(tree.len());
    for (i, p) in tree.iter().enumerate() {
        let above = p.parent.and_then(|at| out.get(at).copied());
        out.push(match above {
            _ if is_agent[i] && above != Some(Role::Own) => Role::Agent,
            None if holds[i] => Role::Shell,
            None => top,
            Some(Role::Own) => Role::Own,
            Some(Role::Agent) if is_tool_shell(p) => Role::Tool,
            Some(Role::Agent) => Role::Own,
            Some(Role::Tool) if is_tool_shell(p) => Role::Tool,
            _ if UNLISTED.contains(&stem(&p.name).as_str()) => Role::Own,
            _ if holds[i] || is_interactive_shell(p) => Role::Shell,
            _ => Role::Left,
        });
    }
    out
}

/// What the Sessions left running, followed from one [`update`](Self::update) to the next.
#[derive(Debug)]
pub struct ProcessWatch {
    /// Every listed process ever seen and still alive, with its terminal.
    seen: HashMap<Key, TerminalId>,
    agent: Option<String>,
    min_age: Duration,
    show_ports: bool,
    ports: HashMap<u32, BTreeSet<u16>>,
    ports_read: Option<Instant>,
}

impl ProcessWatch {
    /// `agent_command` is the one in Settings: its program is never listed, nor is Claude Code
    /// whatever the setting says.
    pub fn new(agent_command: &str) -> Self {
        let words = crate::session::split_command(agent_command);
        Self {
            seen: HashMap::new(),
            agent: words.first().map(|p| stem(p)).filter(|s| !s.is_empty()),
            min_age: MIN_AGE,
            show_ports: false,
            ports: HashMap::new(),
            ports_read: None,
        }
    }

    /// The agent command of Settings, as [`new`](Self::new) takes it; what was seen is kept.
    pub fn set_agent_command(&mut self, agent_command: &str) {
        self.agent = Self::new(agent_command).agent;
    }

    /// Ports are read only while the list is on screen.
    pub fn show_ports(&mut self, on: bool) {
        self.show_ports = on;
        if !on {
            self.ports.clear();
            self.ports_read = None;
        }
    }

    /// Reads the processes now and returns what is left running, by terminal and age.
    pub fn update(&mut self, terminals: &TerminalService) -> Vec<Left> {
        let shells: Vec<(TerminalId, u32)> = terminals
            .ids()
            .into_iter()
            .filter_map(|id| Some((id, terminals.get(id)?.live_pid()?)))
            .collect();
        self.read(&shells)
    }

    fn read(&mut self, shells: &[(TerminalId, u32)]) -> Vec<Left> {
        let roots: Vec<u32> = shells
            .iter()
            .map(|(_, pid)| *pid)
            .chain(self.seen.keys().map(|(pid, _)| *pid))
            .collect();
        let table = ProcessTable::read(&roots);
        if self.show_ports && self.ports_read.is_none_or(|at| at.elapsed() >= PORTS_EVERY) {
            let pids: HashSet<u32> = roots
                .iter()
                .flat_map(|root| table.tree(*root).iter().map(|p| p.pid))
                .collect();
            self.ports = ports::listening(&pids);
            self.ports_read = Some(Instant::now());
        }
        self.observe(shells, |root| table.tree(root), SystemTime::now())
    }

    /// At `self.seen`: Forget what has ended (or whose ID now names another process).
    ///
    /// At `let mut found: HashMap<Key, (&Proc, Option<u32>)> …`: Every listed process still
    /// running, with its listed parent's ID.
    ///
    /// At `let mut dropped: HashSet<Key> = HashSet::new();`: Remembered processes that are not to
    /// be listed after all (they started the agent).
    fn observe<'a>(
        &mut self,
        shells: &[(TerminalId, u32)],
        tree: impl Fn(u32) -> &'a [Proc],
        now: SystemTime,
    ) -> Vec<Left> {
        self.seen
            .retain(|(pid, start), _| tree(*pid).first().is_some_and(|p| p.start == *start));

        let trees: Vec<(TerminalId, u32, Role)> = shells
            .iter()
            .map(|(id, pid)| (*id, *pid, Role::Shell))
            .chain(
                self.seen
                    .iter()
                    .map(|((pid, _), id)| (*id, *pid, Role::Left)),
            )
            .collect();
        let mut found: HashMap<Key, (&Proc, Option<u32>)> = HashMap::new();
        let mut dropped: HashSet<Key> = HashSet::new();
        for (terminal, root, top) in trees {
            let list = tree(root);
            for (p, role) in list.iter().zip(roles(list, top, self.agent.as_deref())) {
                let key = (p.pid, p.start);
                if role != Role::Left || p.pid == std::process::id() {
                    dropped.insert(key);
                    continue;
                }
                self.seen.entry(key).or_insert(terminal);
                let parent = p.parent.map(|at| list[at].pid);
                let entry = found.entry(key).or_insert((p, parent));
                entry.1 = entry.1.or(parent);
            }
        }
        for key in dropped {
            self.seen.remove(&key);
            found.remove(&key);
        }

        let pids: HashSet<u32> = found.keys().map(|(pid, _)| *pid).collect();
        let mut children: HashMap<u32, Vec<Key>> = HashMap::new();
        for (key, (_, parent)) in &found {
            if let Some(parent) = parent.filter(|p| pids.contains(p)) {
                children.entry(parent).or_default().push(*key);
            }
        }

        let mut left: Vec<Left> = Vec::new();
        for (key, (p, parent)) in &found {
            let started = UNIX_EPOCH + Duration::from_secs(p.start);
            let age = now.duration_since(started).unwrap_or_default();
            let Some(&terminal) = self.seen.get(key) else {
                continue;
            };
            if parent.is_some_and(|up| pids.contains(&up)) || age < self.min_age {
                continue;
            }
            let mut members = vec![*key];
            let mut next = 0;
            while next < members.len() {
                for child in children.get(&members[next].0).into_iter().flatten() {
                    if !members.contains(child) {
                        members.push(*child);
                    }
                }
                next += 1;
            }
            let ports: BTreeSet<u16> = members
                .iter()
                .filter_map(|(pid, _)| self.ports.get(pid))
                .flatten()
                .copied()
                .collect();
            left.push(Left {
                terminal,
                closed: shells.iter().all(|(id, _)| *id != terminal),
                pid: p.pid,
                command: if p.cmd.is_empty() {
                    p.name.clone()
                } else {
                    p.cmd.join(" ")
                },
                folder: p.cwd.clone(),
                started,
                ports: ports.into_iter().collect(),
                members,
                agent: self.agent.clone(),
            });
        }
        left.sort_by_key(|l| (l.terminal, l.started, l.pid));
        left
    }
}

/// The processes of `wanted` still running, with everything now under them. A reused ID is
/// not among them, and neither is Kiln, the agent or what would take one of them along.
fn living(wanted: &[Key], agent: Option<&str>) -> Vec<Key> {
    let roots: Vec<u32> = wanted.iter().map(|(pid, _)| *pid).collect();
    let table = ProcessTable::read(&roots);
    let mut out: Vec<Key> = Vec::new();
    for &(pid, start) in wanted {
        let tree = table.tree(pid);
        if tree.first().is_none_or(|p| p.start != start) {
            continue;
        }
        for (p, role) in tree.iter().zip(roles(tree, Role::Left, agent)) {
            let key = (p.pid, p.start);
            if role == Role::Left && p.pid != std::process::id() && !out.contains(&key) {
                out.push(key);
            }
        }
    }
    out
}

/// Ends each of `keys` whose start time still matches: with `signal`, or hard.
pub(crate) fn signal(keys: &[Key], signal: Option<sysinfo::Signal>) {
    let pids: Vec<Pid> = keys.iter().map(|(pid, _)| Pid::from_u32(*pid)).collect();
    let mut system = System::new();
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&pids), ProcessRefreshKind::new());
    for &(pid, start) in keys {
        let found = system.process(Pid::from_u32(pid));
        if let Some(p) = found.filter(|p| p.start_time() == start) {
            match signal {
                Some(signal) => p.kill_with(signal),
                None => Some(p.kill()),
            };
        }
    }
}

#[cfg(unix)]
fn ask_to_end(keys: &[Key]) {
    signal(keys, Some(sysinfo::Signal::Term));
}

/// `taskkill` without `/F`: windows are asked to close. Console programs cannot be asked and
/// are ended hard after the grace time. No `/T`: it follows parent IDs itself, and a reused one
/// leads it to strangers. `keys` already names every process of the tree.
///
/// At `cmd.creation_flags(0x0800_0000);`: CREATE_NO_WINDOW
///
/// At `let _ = cmd.output();`: It fails for console programs; the hard end follows.
#[cfg(windows)]
fn ask_to_end(keys: &[Key]) {
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new("taskkill");
    for (pid, _) in keys {
        cmd.args(["/PID", &pid.to_string()]);
    }
    cmd.creation_flags(0x0800_0000);
    let _ = cmd.output();
}

/// Waits up to `limit` for `keys` to end; returns what is left.
fn wait_for_end(keys: &[Key], agent: Option<&str>, limit: Duration) -> Vec<Key> {
    let until = Instant::now() + limit;
    loop {
        let rest = living(keys, agent);
        if rest.is_empty() || Instant::now() >= until {
            return rest;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Stops `entry`: a polite end for its tree, and a hard one 3 s later for what is left. Only
/// on the user's say. Takes up to a few seconds. When the topmost process's ID and start time
/// no longer match, nothing is stopped.
pub fn stop(entry: &Left) -> Result<()> {
    let fail = |why: &str| Error::Terminal(format!("cannot stop process {}: {why}", entry.pid));
    let agent = entry.agent.as_deref();
    let targets = living(&entry.members, agent);
    if entry
        .members
        .first()
        .is_none_or(|top| !targets.contains(top))
    {
        return Err(fail("it has already ended"));
    }
    ask_to_end(&targets);
    let rest = wait_for_end(&targets, agent, GRACE);
    if rest.is_empty() {
        return Ok(());
    }
    signal(&rest, None);
    if wait_for_end(&rest, agent, GRACE).is_empty() {
        Ok(())
    } else {
        Err(fail("it did not end"))
    }
}

#[cfg(test)]
mod tests;
