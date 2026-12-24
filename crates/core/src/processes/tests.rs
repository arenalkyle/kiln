#![allow(clippy::unwrap_used)]

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::process::{Child, ChildStdout, Command, Stdio};

use super::*;

const HELPER: &str = "KILN_TEST_PROCESS";
const T1: TerminalId = TerminalId(1);

/// Not a test: the child processes of the tests below are this binary running it. Every one
/// ends by itself after a minute, so a failed test leaves nothing behind for long.
// Leaving the listener behind is the point of "shell".
///
/// At `let mut child = helper_command("listen")`: "shell": runs a listener and ends when told to,
/// leaving it behind.
#[allow(clippy::zombie_processes)]
#[test]
fn helper() {
    let Ok(mode) = std::env::var(HELPER) else {
        return;
    };
    if mode == "listen" {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        println!("\nPORT {}", listener.local_addr().unwrap().port());
        std::thread::sleep(Duration::from_secs(60));
    } else {
        let mut child = helper_command("listen")
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).unwrap();
        if line.is_empty() {
            let _ = child.wait();
        }
    }
}

fn helper_command(mode: &str) -> Command {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["processes::tests::helper", "--exact", "--nocapture"])
        .env(HELPER, mode);
    cmd
}

/// A child of the test, killed when the test ends.
struct Spawned(Child);

impl Drop for Spawned {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn port_line(out: ChildStdout) -> u16 {
    BufReader::new(out)
        .lines()
        .map(|l| l.unwrap())
        .find_map(|l| l.strip_prefix("PORT ").and_then(|p| p.parse().ok()))
        .unwrap()
}

/// A "shell" with a listening child, and that child's port.
fn shell() -> (Spawned, u16) {
    let mut child = Spawned(
        helper_command("shell")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let port = port_line(child.0.stdout.take().unwrap());
    (child, port)
}

fn watch() -> ProcessWatch {
    let mut watch = ProcessWatch::new("claude");
    watch.min_age = Duration::ZERO;
    watch.show_ports(true);
    watch
}

fn with_port(left: &[Left], port: u16) -> &Left {
    left.iter().find(|l| l.ports.contains(&port)).unwrap()
}

/// At `let (child, port) = shell();`: The test's "shell" runs a "shell" helper, which runs the
/// listener.
///
/// At `let entry = with_port(&left, port);`: Other tests' children are under this process too.
#[test]
fn a_grandchild_with_a_listener_is_listed_and_stopped_with_its_parent() {
    let (child, port) = shell();
    let mut watch = watch();
    let left = watch.read(&[(T1, std::process::id())]);
    let entry = with_port(&left, port);
    assert_eq!(entry.pid, child.0.id());
    assert_eq!((entry.terminal, entry.closed), (T1, false));
    assert_eq!(entry.members.len(), 2);

    stop(entry).unwrap();
    assert!(living(&entry.members, None).is_empty());
    assert!(TcpListener::bind(("127.0.0.1", port)).is_ok());
    assert!(stop(entry).is_err());
}

/// At `let mut other = entry.clone();`: A reused ID: the same process ID with another start time is
/// left alone.
#[test]
fn a_listener_that_outlives_its_shell_stays_listed_as_closed() {
    let (mut child, port) = shell();
    let mut watch = watch();
    let shells = [(T1, child.0.id())];
    let first = watch.read(&shells);
    let server = with_port(&first, port).pid;
    assert_ne!(server, child.0.id());

    child.0.stdin.take().unwrap().write_all(b"exit\n").unwrap();
    child.0.wait().unwrap();
    let left = watch.read(&[]);
    let entry = with_port(&left, port);
    assert_eq!(
        (entry.pid, entry.terminal, entry.closed),
        (server, T1, true)
    );

    let mut other = entry.clone();
    other.members[0].1 -= 1;
    assert!(stop(&other).is_err());
    assert_eq!(living(&entry.members, None).len(), 1);

    stop(entry).unwrap();
    assert!(watch.read(&[]).is_empty());
}

#[cfg(unix)]
#[test]
fn a_process_that_ignores_sigterm_is_ended_hard() {
    let child = Command::new("sh")
        .args([
            "-c",
            "trap '' TERM; echo ready; i=0; while [ $i -lt 60 ]; do sleep 1; i=$((i+1)); done",
        ])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut child = Spawned(child);
    let mut line = String::new();
    BufReader::new(child.0.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let start = ProcessTable::read(&[child.0.id()]).tree(child.0.id())[0].start;
    let entry = Left {
        terminal: T1,
        closed: false,
        pid: child.0.id(),
        command: String::new(),
        folder: None,
        started: UNIX_EPOCH,
        ports: Vec::new(),
        members: vec![(child.0.id(), start)],
        agent: None,
    };
    let began = Instant::now();
    stop(&entry).unwrap();
    assert!(began.elapsed() >= GRACE);
}

fn proc(pid: u32, parent: Option<usize>, cmd: &[&str]) -> Proc {
    let name = stem(cmd[0]);
    Proc {
        pid,
        start: 100,
        claude: name == "claude",
        shell: crate::folders::is_shell(&name),
        name,
        cmd: cmd.iter().map(|a| (*a).to_owned()).collect(),
        parent,
        cwd: None,
    }
}

fn session() -> Vec<Proc> {
    let tool = "source /h/.claude/shell-snapshots/snapshot-bash-1.sh && eval 'npm run dev'";
    vec![
        proc(1, None, &["pwsh", "-NoLogo"]),
        proc(2, Some(0), &["claude", "--settings", "s.json"]),
        proc(3, Some(1), &["bash", "-c", tool]),
        proc(4, Some(1), &["node", "playwright-mcp"]),
        proc(5, Some(1), &["bash", "-c", "kiln-hook"]),
        proc(6, Some(1), &["cmd", "/d", "/c", "npx some-mcp"]),
        proc(7, Some(2), &["npm", "run", "dev"]),
        proc(8, Some(6), &["node", "vite"]),
        proc(9, Some(3), &["chrome"]),
        proc(10, Some(5), &["node", "mcp-child"]),
        proc(11, Some(0), &["python", "-m", "http.server"]),
        proc(12, Some(0), &["bash", "-l"]),
        proc(13, Some(11), &["sleep", "99"]),
        proc(14, Some(0), &["conhost.exe"]),
    ]
}

fn observe(watch: &mut ProcessWatch, tree: &[Proc], after: u64) -> Vec<Left> {
    watch.observe(
        &[(T1, 1)],
        |root| if root == 1 { tree } else { &[] },
        UNIX_EPOCH + Duration::from_secs(100 + after),
    )
}

#[test]
fn only_what_the_shell_and_the_agents_tools_run_is_listed_and_only_after_ten_seconds() {
    let mut watch = ProcessWatch::new("claude");
    let tree = session();
    assert!(observe(&mut watch, &tree, 9).is_empty());
    let left = observe(&mut watch, &tree, 10);
    let listed: Vec<(u32, usize)> = left.iter().map(|l| (l.pid, l.members.len())).collect();
    assert_eq!(listed, [(7, 2), (11, 1), (13, 1)]);
    assert_eq!(left[0].command, "npm run dev");
}

#[test]
fn a_script_that_runs_the_agent_is_not_listed_but_what_it_runs_beside_it_is() {
    let mut watch = ProcessWatch::new("codex --full-auto");
    let tree = vec![
        proc(1, None, &["zsh"]),
        proc(2, Some(0), &["bash", "start.sh"]),
        proc(3, Some(1), &["node", "/usr/bin/codex.js"]),
        proc(4, Some(1), &["node", "server.js"]),
    ];
    let left = observe(&mut watch, &tree, 60);
    assert_eq!(left.iter().map(|l| l.pid).collect::<Vec<_>>(), [4]);
}
