//! Starting a Session: the agent command, the Kiln-generated Claude Code settings that register
//! `kiln-hook`, the environment the hook relies on, and the Kiln-written log lines.

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use time::OffsetDateTime;

use super::typed::{AgentWatch, Seen, command_line};
use super::{Binding, SessionId, statusline};
use crate::accounts::{self, ENV_CLAUDE_DIR};
use crate::browser::{self, Browser};
use crate::dirs::{Dirs, ENV_CONFIG_DIR, ENV_DATA_DIR};
use crate::error::{Error, Result};
use crate::events::{Entry, KilnEvent, SnapKind, append_line, kiln_line, parse_line};
use crate::folders::ProcessTable;
use crate::settings::{Settings, write_atomic};
use crate::terminal::{
    AgentPhase, GridSize, ShellSpec, SpawnSpec, TerminalHandle, TerminalId, TerminalService,
};
use crate::workspace::Workspace;

/// How long a typed agent may take to show up before its shell counts as a plain shell.
const NEVER_STARTED: Duration = Duration::from_secs(30);

/// Claude Code hook events registered for every Session.
pub const AGENT_HOOK_EVENTS: [&str; 10] = [
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "PermissionRequest",
    "Notification",
    "Stop",
    "SubagentStop",
    "SessionEnd",
];

/// Splits an agent command line into program and arguments. Whitespace separates words;
/// double quotes group (no escapes, so Windows paths stay intact).
pub fn split_command(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let (mut in_quotes, mut started) = (false, false);
    for c in line.chars() {
        match c {
            '"' => {
                in_quotes = !in_quotes;
                started = true;
            }
            c if c.is_whitespace() && !in_quotes => {
                if started {
                    words.push(std::mem::take(&mut cur));
                    started = false;
                }
            }
            c => {
                cur.push(c);
                started = true;
            }
        }
    }
    if started {
        words.push(cur);
    }
    words
}

/// One hook handler of the generated settings. On Windows it is exec form (`args` set, Claude
/// Code 2.1.139+): no shell, so nothing depends on Git Bash, PowerShell or quoting; in
/// PowerShell a quoted path alone is only a string. Elsewhere it is the quoted path for `sh`.
fn hook_entry(hook: &Path, windows: bool) -> Value {
    let path = hook.to_string_lossy().replace('\\', "/");
    if windows {
        json!({ "type": "command", "command": path, "args": [] })
    } else {
        json!({ "type": "command", "command": format!("\"{path}\"") })
    }
}

/// True for the events that are matched by tool name.
fn takes_matcher(event: &str) -> bool {
    matches!(
        event,
        "PreToolUse" | "PostToolUse" | "PostToolUseFailure" | "PermissionRequest"
    )
}

/// Contents of the `--settings` file: `kiln-hook` registered for [`AGENT_HOOK_EVENTS`] (only
/// [`takes_matcher`] events carry one) and as the `statusLine`, with the user's other `statusLine`
/// `keys`. With `full`, Claude prints in full (ADR-0034).
pub fn agent_settings_json(
    hook: &Path,
    keys: &serde_json::Map<String, Value>,
    full: bool,
) -> String {
    let entry = hook_entry(hook, cfg!(windows));
    let mut hooks = serde_json::Map::new();
    for event in AGENT_HOOK_EVENTS {
        let mut group = serde_json::Map::new();
        if takes_matcher(event) {
            group.insert("matcher".into(), json!("*"));
        }
        group.insert("hooks".into(), json!([entry]));
        hooks.insert(event.into(), Value::Array(vec![Value::Object(group)]));
    }
    let line = statusline::entry(hook, statusline::powershell_only(), keys);
    let mut doc = json!({ "hooks": Value::Object(hooks), "statusLine": line });
    if full {
        doc["verbose"] = Value::Bool(true);
    }
    serde_json::to_string_pretty(&doc).unwrap_or_default() + "\n"
}

/// `kiln-hook` next to the running executable, or next to its parent folder (test binaries run
/// from `target/<profile>/deps`).
pub fn default_hook_path() -> Result<PathBuf> {
    let name = format!("kiln-hook{}", std::env::consts::EXE_SUFFIX);
    let exe = std::env::current_exe().map_err(|e| Error::Session(format!("no exe path: {e}")))?;
    let dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    let candidates = [Some(dir.clone()), dir.parent().map(Path::to_path_buf)];
    candidates
        .into_iter()
        .flatten()
        .map(|d| d.join(&name))
        .find(|p| p.is_file())
        .ok_or_else(|| {
            Error::Session(format!(
                "{name} not found next to {} (build it with `cargo build --workspace`)",
                exe.display()
            ))
        })
}

/// `path` with the folder of `hook` in front, when the `kiln` CLI is installed there. `None`
/// (leave PATH alone) otherwise, or when the result cannot be expressed.
fn path_with_cli(hook: &Path, path: Option<std::ffi::OsString>) -> Option<String> {
    let dir = hook.parent()?;
    if !dir
        .join(format!("kiln{}", std::env::consts::EXE_SUFFIX))
        .is_file()
    {
        return None;
    }
    let rest = path.iter().flat_map(std::env::split_paths);
    let dirs = std::iter::once(dir.to_path_buf()).chain(rest.filter(|d| d != dir));
    std::env::join_paths(dirs).ok()?.into_string().ok()
}

/// Current branch of the repository containing `cwd`; `None` outside a repository, on a
/// detached HEAD, when git is missing, or when it takes longer than two seconds.
pub fn current_branch(cwd: &Path) -> Option<String> {
    let mut child = Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < Duration::from_secs(2) => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    if !status.success() {
        return None;
    }
    let out = child.wait_with_output().ok()?;
    let branch = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!branch.is_empty() && branch != "HEAD").then_some(branch)
}

/// At `let file = program.rsplit(['/', …`: Both separators: a Windows path in Settings must be
/// understood on any OS.
pub fn is_claude(program: &str) -> bool {
    let file = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let stem = file.split('.').next().unwrap_or(file);
    stem.eq_ignore_ascii_case("claude")
}

/// A Session whose log has its `session_started` line and whose terminal is ready to spawn.
#[derive(Debug, Clone)]
pub struct PreparedSession {
    pub id: SessionId,
    pub binding: Binding,
    /// Run this in a terminal (see [`TerminalService::spawn`]).
    pub spawn: SpawnSpec,
    /// Tab title: the Ticket ID or "Scratch".
    pub title: String,
    /// The Session's browser (ADR-0008); killed when the terminal exits.
    pub browser: Option<Arc<Browser>>,
    /// Why there is no browser although Settings asks for one. The Session starts anyway.
    pub browser_error: Option<String>,
    /// What went wrong with the Kit ([`crate::kit`]). The Session starts anyway.
    pub kit_problem: Option<String>,
    /// The agent command line to type into [`Self::spawn`]'s shell ([`StartOptions::shell`]).
    pub typed: Option<String>,
    /// What bringing the account's folder up to date should tell the user.
    pub notices: Vec<String>,
    /// The agent is Claude Code (by its program name).
    claude: bool,
    /// Its `--settings` file asks for full output.
    full_output: bool,
    log: PathBuf,
}

fn log_path(dirs: &Dirs, id: &SessionId) -> PathBuf {
    dirs.events_dir().join(format!("{id}.jsonl"))
}

/// The hook's trimming limit; absent means that trimming is off.
const ENV_TRIM_OUTPUT: &str = "KILN_TRIM_OUTPUT_CHARS";
/// How long and how much of the hook's saved outputs is kept.
const OUTPUT_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 3600);
const OUTPUT_MAX_BYTES: u64 = 500 * 1024 * 1024;

/// Removes saved outputs (`<data>/output/<session>/<n>.txt`) older than `max_age`, then the
/// oldest until at most `max_bytes` are left, and the folders this empties.
fn sweep_outputs(dirs: &Dirs, max_age: Duration, max_bytes: u64) {
    let Ok(sessions) = std::fs::read_dir(dirs.data_dir().join("output")) else {
        return;
    };
    let mut kept = Vec::new();
    let mut folders = Vec::new();
    for session in sessions.flatten() {
        folders.push(session.path());
        let Ok(files) = std::fs::read_dir(session.path()) else {
            continue;
        };
        for file in files.flatten() {
            let Ok(meta) = file.metadata() else { continue };
            let Ok(modified) = meta.modified() else {
                continue;
            };
            if modified.elapsed().is_ok_and(|age| age > max_age) {
                let _ = std::fs::remove_file(file.path());
            } else {
                kept.push((modified, meta.len(), file.path()));
            }
        }
    }
    kept.sort();
    let mut total: u64 = kept.iter().map(|(_, len, _)| len).sum();
    for (_, len, path) in kept {
        if total <= max_bytes {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            total -= len;
        }
    }
    for folder in folders {
        let _ = std::fs::remove_dir(folder);
    }
}

fn workspace_key(ws: &Workspace) -> String {
    std::fs::canonicalize(ws.root())
        .unwrap_or_else(|_| ws.root().to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// Canonical Workspace key as written to the log (what the index matches Sessions on).
pub fn workspace_key_of(ws: &Workspace) -> String {
    workspace_key(ws)
}

/// Launches the Session's browser and returns it with the MCP config file that points the
/// agent's Playwright at it.
fn start_browser(dirs: &Dirs, id: &SessionId, mcp: &[String]) -> Result<(Arc<Browser>, PathBuf)> {
    let exe = browser::find_browser().ok_or_else(|| {
        Error::Session("browser: no Chrome, Edge or Chromium found (set KILN_CHROME)".into())
    })?;
    let browser =
        Browser::launch_with_fallback(&exe, &dirs.data_dir().join("browser").join(id.as_str()))?;
    let config = browser.write_mcp_config(mcp)?;
    Ok((browser, config))
}

/// Options of [`prepare_session_opts`].
#[derive(Debug, Clone)]
pub struct StartOptions {
    /// Use this ID instead of generating one (the app hands out the ID before the slow part runs).
    pub id: Option<SessionId>,
    /// Take the start snapshot (default). It can take a while in a big repository, so call
    /// [`prepare_session_opts`] off the UI thread.
    pub snapshot: bool,
    /// Spawn this shell and type the agent command into it, so that the shell stays when the
    /// agent exits. `None` spawns the agent itself.
    pub shell: Option<ShellSpec>,
    /// Resume this Claude conversation (`--resume <id>`); it is logged as `resumed_from`.
    pub resume: Option<String>,
    /// The id of the further Claude account to run in; `None` (or blank) means the first.
    pub account: Option<String>,
    /// The model to start Claude with (`--model`); `None` leaves the agent command's.
    pub model: Option<String>,
    /// The first account, whose files the other shares; `None` takes it from Kiln's environment.
    pub first_account: Option<accounts::First>,
    /// A Ghost's Session (ADR-0021): no browser, no Primer and no status line, and of the agent
    /// command only the program counts.
    pub ghost: bool,
}

/// Whether the Session is a Ghost's, from its log.
pub fn is_ghost(dirs: &Dirs, id: &SessionId) -> bool {
    std::fs::read_to_string(log_path(dirs, id)).is_ok_and(|text| {
        text.lines()
            .filter(|l| l.contains("\"session_ghost\""))
            .any(|l| {
                parse_line(l).is_ok_and(|r| matches!(r.entry, Entry::Kiln(KilnEvent::SessionGhost)))
            })
    })
}

/// The account of a Session, from its log; `None` for the first account.
pub fn account_of(dirs: &Dirs, id: &SessionId) -> Option<String> {
    let text = std::fs::read_to_string(log_path(dirs, id)).ok()?;
    text.lines()
        .filter(|l| l.contains("\"session_account\""))
        .find_map(|l| match parse_line(l) {
            Ok(record) => match record.entry {
                Entry::Kiln(KilnEvent::SessionAccount { account }) => Some(account),
                _ => None,
            },
            Err(_) => None,
        })
}

/// The config folder of the account `id`, brought up to date, and the notices of doing that.
fn use_account(
    dirs: &Dirs,
    settings: &Settings,
    id: &str,
    first: Option<&accounts::First>,
) -> Result<(PathBuf, Vec<String>)> {
    let account = settings
        .accounts
        .iter()
        .find(|a| a.id == id)
        .ok_or_else(|| Error::Session(format!("no Claude account {id:?} in Settings")))?;
    let folder = accounts::folder(dirs, account)?;
    let first = first
        .cloned()
        .or_else(|| accounts::First::from_env(|k| std::env::var_os(k)))
        .ok_or(Error::NoHomeDir)?;
    let notices = accounts::share::share(&first, &folder)?;
    Ok((folder, notices))
}

impl Default for StartOptions {
    fn default() -> Self {
        Self {
            id: None,
            snapshot: true,
            shell: None,
            resume: None,
            account: None,
            model: None,
            first_account: None,
            ghost: false,
        }
    }
}

/// [`prepare_session_opts`] with the default options.
pub fn prepare_session(
    ws: &Workspace,
    dirs: &Dirs,
    settings: &Settings,
    hook: &Path,
    binding: Binding,
    cwd: &Path,
) -> Result<PreparedSession> {
    prepare_session_opts(
        ws,
        dirs,
        settings,
        hook,
        binding,
        cwd,
        &StartOptions::default(),
    )
}

/// Writes the agent settings and the `session_started` log line, takes the start snapshot when
/// `cwd` is in a git repository (before the agent exists, so the snapshot is the state it
/// started from), and builds the terminal spec. Spawn the terminal next, then call
/// [`PreparedSession::attached`] (or [`PreparedSession::failed`]). `hook` is the `kiln-hook`
/// binary ([`default_hook_path`]).
///
/// At `words.push("--mcp-config".into());`: Variadic flag: another flag has to follow it.
///
/// At `let name = if keys.is_empty()`: One file per distinct content: Sessions in different folders
/// must not overwrite each other's.
///
/// At `let (program, words, typed) = match &opts.shell`: Before anything is written, so that a
/// command that cannot be typed leaves no record.
///
/// At `crate::primer::write_primer_for(ws, dirs, &id, …`: Best effort: a Session still starts
/// without a Primer.
///
/// At `if let Some(path) = path_with_cli(hook, …`: Agents run `kiln` by name (see the Primer), and
/// an installed Kiln is not on PATH everywhere.
pub fn prepare_session_opts(
    ws: &Workspace,
    dirs: &Dirs,
    settings: &Settings,
    hook: &Path,
    binding: Binding,
    cwd: &Path,
    opts: &StartOptions,
) -> Result<PreparedSession> {
    let mut words = split_command(&settings.agent_command);
    if words.is_empty() {
        return Err(Error::Session(
            "the agent command in Settings is empty".into(),
        ));
    }
    let program = words.remove(0);
    let claude = is_claude(&program);
    if opts.ghost {
        if !claude {
            return Err(Error::Session(
                "a Ghost needs Claude Code as the agent command in Settings".into(),
            ));
        }
        words.clear();
    }
    if claude && let Some(model) = &opts.model {
        words.push("--model".into());
        words.push(model.clone());
    }
    if let Some(conversation) = &opts.resume
        && !(claude && crate::restore::is_conversation_id(conversation))
    {
        return Err(Error::Session(format!(
            "cannot resume {conversation:?} with the agent command in Settings"
        )));
    }
    let id = opts.id.clone().unwrap_or_else(SessionId::generate);
    let picked = opts.account.as_deref().filter(|a| !a.is_empty());
    let served = match claude {
        true => accounts::serving(settings, picked)?,
        false => picked.map(str::to_owned),
    };
    // A resumed conversation is in the folder of the account it was started on.
    let account = match opts.resume {
        Some(_) => picked,
        None => served.as_deref(),
    };
    let (folder, notices) = match account {
        Some(account) => {
            let (folder, notices) =
                use_account(dirs, settings, account, opts.first_account.as_ref())?;
            (Some(folder), notices)
        }
        None => (None, Vec::new()),
    };
    let (mut browser, mut browser_error) = (None, None);
    let (mut kit_agents, mut kit_problem) = (Vec::new(), None);
    let full_output =
        claude && !opts.ghost && settings.full_output(|k| std::env::var_os(k).is_some());
    if opts.ghost {
        // The step writes the file and removes it again.
        let file = crate::ghost::settings_file(dirs, &id);
        words.push("--settings".into());
        words.push(file.to_string_lossy().into_owned());
    } else if claude {
        let first = opts
            .first_account
            .clone()
            .or_else(|| accounts::First::from_env(|k| std::env::var_os(k)));
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
        let of = crate::kit::KitFor {
            root: ws.root(),
            workspace: &workspace_key(ws),
            claude_dir: folder
                .as_deref()
                .or(first.as_ref().map(|f| f.dir.as_path())),
            cwd,
            home: home.as_deref().map(Path::new),
        };
        let _ = crate::savings::observe(dirs, settings);
        match crate::kit::write(dirs, settings, &of) {
            Ok(kit) => {
                words.push("--plugin-dir".into());
                words.push(kit.dir.to_string_lossy().into_owned());
                kit_problem = (!kit.problems.is_empty()).then(|| kit.problems.join("; "));
                kit_agents = kit.agents;
            }
            Err(e) => kit_problem = Some(format!("the Kit: {e}")),
        }
        let mcp = split_command(&settings.playwright_mcp_command);
        if !mcp.is_empty() {
            match start_browser(dirs, &id, &mcp) {
                Ok((b, config)) => {
                    words.push("--mcp-config".into());
                    words.push(config.to_string_lossy().into_owned());
                    browser = Some(b);
                }
                Err(e) => browser_error = Some(e.to_string()),
            }
        }
        let keys = statusline::user_keys(cwd, |k| match &folder {
            Some(folder) if k == ENV_CLAUDE_DIR => Some(folder.clone().into_os_string()),
            _ => std::env::var_os(k),
        });
        let base = if full_output {
            "claude-settings-full"
        } else {
            "claude-settings"
        };
        let name = if keys.is_empty() {
            format!("{base}.json")
        } else {
            let mut hasher = std::hash::DefaultHasher::new();
            Value::Object(keys.clone()).to_string().hash(&mut hasher);
            format!("{base}-{:016x}.json", hasher.finish())
        };
        let file = dirs.agent_dir().join(name);
        let text = agent_settings_json(hook, &keys, full_output);
        if std::fs::read_to_string(&file).ok().as_deref() != Some(text.as_str()) {
            write_atomic(&file, text.as_bytes())?;
        }
        words.push("--settings".into());
        words.push(file.to_string_lossy().into_owned());
    }
    if let Some(conversation) = &opts.resume {
        words.push("--resume".into());
        words.push(conversation.clone());
    }
    let (program, words, typed) = match &opts.shell {
        Some(shell) => {
            let line = command_line(&shell.program, &program, &words)?;
            (shell.program.clone(), shell.args.clone(), Some(line))
        }
        None => (program, words, None),
    };
    let log = log_path(dirs, &id);
    let started = KilnEvent::SessionStarted {
        binding: binding.clone(),
        workspace: workspace_key(ws),
        cwd: cwd.to_string_lossy().into_owned(),
        agent: settings.agent_command.clone(),
        branch: current_branch(cwd),
        pid: Some(std::process::id()),
        resumed_from: opts.resume.clone(),
    };
    if !opts.ghost {
        crate::primer::write_primer_with_agents(
            ws,
            dirs,
            &id,
            &binding,
            settings.tickets_enabled,
            &kit_agents,
        );
    }
    crate::primer::sweep_primers(dirs, Duration::from_secs(7 * 24 * 3600));
    sweep_outputs(dirs, OUTPUT_MAX_AGE, OUTPUT_MAX_BYTES);
    append_line(
        &log,
        &kiln_line(id.as_str(), OffsetDateTime::now_utc(), &started),
    )?;
    if let Some(account) = account {
        let event = KilnEvent::SessionAccount {
            account: account.to_owned(),
        };
        append_line(
            &log,
            &kiln_line(id.as_str(), OffsetDateTime::now_utc(), &event),
        )?;
    }
    if opts.ghost {
        let event = KilnEvent::SessionGhost;
        append_line(
            &log,
            &kiln_line(id.as_str(), OffsetDateTime::now_utc(), &event),
        )?;
    }
    if opts.snapshot {
        crate::git::snapshot::record(&log, id.as_str(), SnapKind::Start, cwd);
    }
    let mut env = vec![
        ("KILN_SESSION".to_owned(), id.to_string()),
        (
            ENV_DATA_DIR.to_owned(),
            dirs.data_dir().to_string_lossy().into_owned(),
        ),
        (
            ENV_CONFIG_DIR.to_owned(),
            dirs.config_dir().to_string_lossy().into_owned(),
        ),
        (
            "KILN_WORKSPACE".to_owned(),
            ws.root().to_string_lossy().into_owned(),
        ),
    ];
    if let Binding::Ticket(ticket) = &binding {
        env.push(("KILN_TICKET".to_owned(), ticket.clone()));
    }
    let mut env_remove = Vec::new();
    if let Some(folder) = folder {
        env_remove = accounts::LOGIN_ENV.map(str::to_owned).to_vec();
        env.push((
            ENV_CLAUDE_DIR.to_owned(),
            folder.to_string_lossy().into_owned(),
        ));
    }
    if let Some(path) = path_with_cli(hook, std::env::var_os("PATH")) {
        env.push(("PATH".to_owned(), path));
    }
    if settings.trim_output {
        env.push((
            ENV_TRIM_OUTPUT.to_owned(),
            settings.trim_output_chars.to_string(),
        ));
    } else {
        env_remove.push(ENV_TRIM_OUTPUT.to_owned());
    }
    Ok(PreparedSession {
        title: binding.label(),
        id,
        binding,
        browser,
        browser_error,
        kit_problem,
        typed,
        claude,
        full_output,
        notices,
        spawn: SpawnSpec {
            program: Some(program),
            args: words,
            cwd: Some(cwd.to_path_buf()),
            env,
            env_remove,
            size: GridSize::DEFAULT,
        },
        log,
    })
}

impl PreparedSession {
    /// At `let _ = append_line`: Best effort: a Session still works when its log cannot be appended
    /// to.
    pub(crate) fn record(&self, event: &KilnEvent) {
        let _ = append_line(
            &self.log,
            &kiln_line(self.id.as_str(), OffsetDateTime::now_utc(), event),
        );
    }

    /// Records the terminal, types [`Self::typed`] and watches, in the background, the typed
    /// agent and the terminal's exit.
    ///
    /// At `let closing = self.clone();`: Written before the kill, on the closing thread: it is on
    /// disk even when Kiln is quitting.
    ///
    /// At `let mut watch = this.typed.as_ref().map(|_| …`: Polling: waiting on the handle would
    /// need a lock path of its own.
    ///
    /// At `if (ticks.is_multiple_of(5) || …`: The process list: once a second, and on every tick
    /// until the agent is seen, so that one that exits right away is noticed too.
    ///
    /// At `Seen::NotYet =>`: Typed, and nothing ever ran (not found, or gone at once): the shell
    /// must not look like an agent forever.
    ///
    /// At `let code = (this.typed.is_none() && …`: The status of a process Kiln killed is not the
    /// Session's outcome. Nor is a shell's status that of the agent typed into it.
    pub fn attached(&self, terminal: &TerminalHandle) {
        self.record(&KilnEvent::TerminalAttached {
            terminal: terminal.id().0,
        });
        let closing = self.clone();
        terminal.on_kill(move || closing.record(&KilnEvent::TerminalClosed));
        if self.full_output {
            terminal.set_full_output();
        }
        if let Some(line) = &self.typed {
            terminal.set_agent_phase(AgentPhase::Starting);
            type_line(terminal.clone(), line.clone());
        }
        let claude = self.claude;
        let (terminal, this) = (terminal.clone(), self.clone());
        let _ = std::thread::Builder::new()
            .name(format!("session-exit-{}", self.id))
            .spawn(move || {
                let mut watch = this.typed.as_ref().map(|_| AgentWatch::new(claude));
                let started = Instant::now();
                let mut ticks = 0u32;
                let code = loop {
                    if let Some(code) = terminal.exit_status() {
                        break code;
                    }
                    std::thread::sleep(Duration::from_millis(200));
                    ticks = ticks.wrapping_add(1);
                    if (ticks.is_multiple_of(5) || terminal.agent_phase() == AgentPhase::Starting)
                        && let Some(w) = &mut watch
                        && let Some(pid) = terminal.live_pid()
                    {
                        let table = ProcessTable::read(&[pid]);
                        let children = table.children(pid);
                        match w.observe(&children, table.has_claude(pid), Instant::now()) {
                            Seen::NotYet => {
                                if children.is_empty() && started.elapsed() > NEVER_STARTED {
                                    terminal.set_agent_phase(AgentPhase::Exited);
                                }
                            }
                            Seen::Running => terminal.set_agent_phase(AgentPhase::Running),
                            Seen::Exited => {
                                this.agent_exited(&terminal);
                                watch = None;
                            }
                        }
                    }
                };
                if let Some(browser) = &this.browser {
                    browser.kill();
                }
                let code = (this.typed.is_none() && !terminal.killed_by_kiln()).then_some(code);
                this.record(&KilnEvent::TerminalExited { code });
            });
    }

    /// The typed agent is gone and its shell is left: the Session is over.
    fn agent_exited(&self, terminal: &TerminalHandle) {
        terminal.set_agent_phase(AgentPhase::Exited);
        if let Some(browser) = &self.browser {
            browser.kill();
        }
        self.record(&KilnEvent::SessionEnded {
            reason: "agent exited".into(),
        });
    }

    /// Records that the terminal could not be started.
    pub fn failed(&self, error: &str) {
        self.record(&KilnEvent::StartFailed {
            error: error.to_owned(),
        });
    }
}

/// Types `line` once a view has sized the terminal and the shell has printed something and gone
/// quiet, or after five seconds (a Session no window shows). A line echoed at the spawn size and
/// then resized is redrawn over itself by some shells (macOS `sh`), and so is one typed into a
/// shell that missed the resize while starting: the size is announced again first.
/// Not [`TerminalHandle::write_user`]: it is not the user's draft.
///
/// At `if now != (seen, sized)`: The size counts as a change too: the shell gets quiet time to take
/// it.
///
/// At `terminal.announce_size();`: The shell has printed its prompt, so it listens by now; it
/// handles the signal before it reads the line.
fn type_line(terminal: TerminalHandle, line: String) {
    let _ = std::thread::Builder::new()
        .name("session-type".into())
        .spawn(move || {
            let start = Instant::now();
            let (mut seen, mut sized, mut since) = (0, false, start);
            while start.elapsed() < Duration::from_secs(5) && terminal.is_alive() {
                let now = (terminal.generation(), terminal.is_sized());
                if now != (seen, sized) {
                    ((seen, sized), since) = (now, Instant::now());
                } else if sized && seen > 0 && since.elapsed() >= Duration::from_millis(300) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            terminal.announce_size();
            terminal.write(format!("{line}\r").as_bytes());
        });
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartedSession {
    pub id: SessionId,
    pub terminal: TerminalId,
}

/// Starts a Session in a new terminal of `terminals`: [`prepare_session`], spawn, attach.
pub fn start_session(
    ws: &Workspace,
    dirs: &Dirs,
    settings: &Settings,
    hook: &Path,
    terminals: &TerminalService,
    binding: Binding,
    cwd: &Path,
) -> Result<StartedSession> {
    let prepared = prepare_session(ws, dirs, settings, hook, binding, cwd)?;
    match terminals.spawn(prepared.spawn.clone()) {
        Ok(terminal) => {
            if let Some(handle) = terminals.get(terminal) {
                prepared.attached(&handle);
            }
            Ok(StartedSession {
                id: prepared.id,
                terminal,
            })
        }
        Err(e) => {
            prepared.failed(&e.to_string());
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn saved_outputs_are_swept_by_age_and_size() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dirs = super::Dirs::new(tmp.path().join("c"), tmp.path().join("d"));
        let folder = dirs.data_dir().join("output").join("s");
        std::fs::create_dir_all(&folder).expect("dir");
        let day = std::time::Duration::from_secs(24 * 3600);
        for (name, days) in [("1.txt", 8), ("2.txt", 2), ("3.txt", 1)] {
            let file = std::fs::File::create(folder.join(name)).expect("file");
            file.set_len(10).expect("len");
            file.set_modified(std::time::SystemTime::now() - day * days)
                .expect("time");
        }
        super::sweep_outputs(&dirs, day * 7, 15);
        assert!(!folder.join("1.txt").exists() && !folder.join("2.txt").exists());
        assert!(folder.join("3.txt").exists());
        super::sweep_outputs(&dirs, day * 7, 0);
        assert!(!folder.exists());
    }

    /// At `assert!(!typed(std::time::Duration::from_secs(3)), …`: No view has sized it: a prompt
    /// that has long gone quiet is not enough.
    #[test]
    fn a_session_line_waits_for_the_terminal_to_get_its_size() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let service = crate::terminal::TerminalService::new();
        let id = service
            .spawn(crate::terminal::SpawnSpec {
                cwd: Some(tmp.path().to_path_buf()),
                ..Default::default()
            })
            .expect("shell");
        let terminal = service.get(id).expect("terminal");
        super::type_line(terminal.clone(), "echo kiln-typed".into());
        let typed = |wait| terminal.wait_for(wait, |m| m.screen_has_line("kiln-typed"));
        assert!(!typed(std::time::Duration::from_secs(3)), "typed unsized");
        terminal.resize(crate::terminal::GridSize {
            cols: 81,
            lines: 30,
        });
        assert!(typed(std::time::Duration::from_secs(30)), "never typed");
    }

    /// At `const SHELL: &str = r#"size=$(stty size); echo …`: Stands in for a starting shell: it
    /// reads the size, and only later listens for changes.
    #[cfg(unix)]
    #[test]
    fn a_shell_that_missed_the_resize_learns_the_size_before_its_line() {
        const SHELL: &str = r#"size=$(stty size); echo start; read go
            trap 'size=$(stty size)' WINCH; echo ready; read line; echo "believes $size""#;
        let service = crate::terminal::TerminalService::new();
        let id = service
            .spawn(crate::terminal::SpawnSpec {
                program: Some("/bin/bash".into()),
                args: ["--noprofile", "--norc", "-c", SHELL]
                    .map(Into::into)
                    .to_vec(),
                ..Default::default()
            })
            .expect("bash");
        let terminal = service.get(id).expect("terminal");
        let shows = |line: &str| {
            terminal.wait_for(std::time::Duration::from_secs(30), |m| {
                m.screen_has_line(line)
            })
        };
        assert!(shows("start"), "never started");
        terminal.resize(crate::terminal::GridSize {
            cols: 81,
            lines: 30,
        });
        terminal.write(b"go\r");
        assert!(shows("ready"), "never listened");
        super::type_line(terminal.clone(), "x".into());
        assert!(shows("believes 30 81"), "kept the old size");
    }

    #[test]
    fn path_gets_the_cli_folder_first_only_when_the_cli_is_there() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let hook = tmp.path().join("kiln-hook");
        let old = std::env::join_paths([Path::new("other"), tmp.path()]).expect("join");
        assert_eq!(super::path_with_cli(&hook, Some(old.clone())), None);

        let cli = format!("kiln{}", std::env::consts::EXE_SUFFIX);
        std::fs::write(tmp.path().join(cli), "").expect("write");
        let new = super::path_with_cli(&hook, Some(old)).expect("path");
        let dirs: Vec<_> = std::env::split_paths(&new).collect();
        assert_eq!(dirs, [tmp.path(), Path::new("other")]);
    }

    use super::*;

    #[test]
    fn command_lines_split_into_words() {
        assert_eq!(split_command("claude"), ["claude"]);
        assert_eq!(
            split_command("  my-agent --fast  x "),
            ["my-agent", "--fast", "x"]
        );
        assert_eq!(
            split_command(r#""C:\Program Files\a b\agent.exe" --flag "two words" """#),
            [r"C:\Program Files\a b\agent.exe", "--flag", "two words", ""]
        );
        assert!(split_command("   ").is_empty());
    }

    #[test]
    fn windows_hooks_use_exec_form_so_no_shell_reads_the_path() {
        let entry = hook_entry(Path::new(r"C:\Users\a b\it's $x & (y)\kiln-hook.exe"), true);
        assert_eq!(entry["command"], "C:/Users/a b/it's $x & (y)/kiln-hook.exe");
        assert_eq!(entry["args"], json!([]));
    }

    #[test]
    fn unix_hooks_stay_a_quoted_shell_command() {
        let entry = hook_entry(Path::new("/opt/a b/kiln-hook"), false);
        assert_eq!(entry["command"], "\"/opt/a b/kiln-hook\"");
        assert!(entry.get("args").is_none());
    }

    #[test]
    fn agent_settings_register_every_event_once() {
        let text =
            agent_settings_json(Path::new("/opt/kiln/kiln-hook"), &Default::default(), false);
        let v: Value = serde_json::from_str(&text).unwrap();
        let hooks = v["hooks"].as_object().unwrap();
        assert_eq!(hooks.len(), AGENT_HOOK_EVENTS.len());
        for event in AGENT_HOOK_EVENTS {
            let groups = hooks[event].as_array().unwrap();
            assert_eq!(groups.len(), 1);
            let inner = groups[0]["hooks"].as_array().unwrap();
            assert_eq!(inner[0]["type"], "command");
            let hook = Path::new("/opt/kiln/kiln-hook");
            assert_eq!(inner[0], hook_entry(hook, cfg!(windows)));
            let tool_event = [
                "PreToolUse",
                "PostToolUse",
                "PostToolUseFailure",
                "PermissionRequest",
            ]
            .contains(&event);
            assert_eq!(groups[0].get("matcher").is_some(), tool_event, "{event}");
        }
    }

    #[test]
    fn only_claude_gets_the_settings_flag() {
        assert!(is_claude("claude"));
        assert!(is_claude(r"C:\x\Claude.cmd"));
        assert!(!is_claude("my-agent"));
        assert!(!is_claude("claude-fake"));
    }
}
