//! Terminal service: owns every terminal (pty + `alacritty_terminal` emulator state, incl.
//! scrollback). Windows are views onto it; a terminal's lifetime is never tied to a window.
//!
//! Pure helpers used by renderers live in the submodules: [`colors`], [`keys`], [`mouse`],
//! [`scroll`] and [`snapshot`].

pub mod colors;
pub mod find;
pub mod fold;
pub mod fold_box;
mod input;
pub mod keys;
pub mod linktext;
mod model;
pub mod mouse;
pub mod prompt_box;
pub mod row_map;
mod run_screen;
pub mod scroll;
#[cfg(test)]
mod scroll_regression;
pub mod select;
pub mod snapshot;
mod status;
pub mod type_path;

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};

pub use alacritty_terminal::term::TermMode;
pub use alacritty_terminal::vte::ansi::{CursorShape, Rgb};
pub use model::{DEFAULT_SCROLLBACK, GridSize, Listener, TermModel};
use run_screen::{CONFIRM_WITHIN, Watch};
pub use status::Signal;
use status::{Found, STATUS_QUERY_REPLY, StatusScanner};

use crate::error::{Error, Result};
use crate::folders::{
    Folders, ProcessTable, ReportScanner, is_powershell, is_shell, powershell_args,
};

/// Text the user typed or pasted into a terminal at one moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextInput {
    pub at: time::OffsetDateTime,
    pub chars: u32,
}

/// How many [`TextInput`]s a terminal remembers.
pub const MAX_TEXT_INPUTS: usize = 256;

/// The characters in the bytes of one key press when it is plain text (no escape sequence, no
/// control character), else `None`.
pub fn typed_chars(bytes: &[u8]) -> Option<u32> {
    let text = std::str::from_utf8(bytes).ok()?;
    if text.is_empty() || text.chars().any(char::is_control) {
        return None;
    }
    u32::try_from(text.chars().count()).ok()
}

/// Stable handle for a terminal within one process.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct TerminalId(pub u64);

/// What to run. `program: None` means the system shell.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct SpawnSpec {
    pub program: Option<String>,
    pub args: Vec<String>,
    /// Working directory; the user's home when `None`.
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    /// Inherited variables the program does not get; [`Self::env`] is set after.
    pub env_remove: Vec<String>,
    pub size: GridSize,
}

fn set_env(cmd: &mut CommandBuilder, spec: &SpawnSpec) {
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    for k in &spec.env_remove {
        cmd.env_remove(k);
    }
    for (k, v) in &spec.env {
        cmd.env(k, v);
    }
}

#[cfg(test)]
mod env_tests {
    use super::*;

    #[test]
    fn inherited_variables_can_be_removed() {
        let mut cmd = CommandBuilder::new("x");
        cmd.env("KILN_GONE", "inherited");
        cmd.env("KILN_KEPT", "inherited");
        let spec = SpawnSpec {
            env: vec![("KILN_SET".into(), "new".into())],
            env_remove: vec!["KILN_GONE".into()],
            ..SpawnSpec::default()
        };
        set_env(&mut cmd, &spec);
        assert!(cmd.get_env("KILN_GONE").is_none());
        assert!(cmd.get_env("KILN_KEPT").is_some());
        assert!(cmd.get_env("KILN_SET").is_some());
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellSpec {
    pub program: String,
    pub args: Vec<String>,
}

fn on_path(exe: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(exe).is_file()))
        .unwrap_or(false)
}

/// Default system shell: pwsh, powershell, then cmd on Windows; the login shell (`$SHELL`,
/// started as a login shell) elsewhere.
pub fn default_shell() -> ShellSpec {
    if cfg!(windows) {
        for exe in ["pwsh.exe", "powershell.exe"] {
            if on_path(exe) {
                return ShellSpec {
                    program: exe.into(),
                    args: vec!["-NoLogo".into()],
                };
            }
        }
        ShellSpec {
            program: "cmd.exe".into(),
            args: vec![],
        }
    } else {
        let program = std::env::var("SHELL")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "/bin/sh".into());
        ShellSpec {
            program,
            args: vec!["-l".into()],
        }
    }
}

/// Whether `program` with `args` is a shell that only waits for commands.
fn is_plain_shell(program: &str, args: &[String]) -> bool {
    const FLAGS: [&str; 8] = [
        "--noediting",
        "-l",
        "-i",
        "-NoLogo",
        "-NoProfile",
        "--noprofile",
        "--norc",
        "/d",
    ];
    let name = Path::new(program).file_name().and_then(|n| n.to_str());
    name.is_some_and(is_shell) && args.iter().all(|a| FLAGS.contains(&a.as_str()))
}

/// How far the agent typed into a shell got (see [`crate::session::StartOptions::shell`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AgentPhase {
    /// No agent was typed: the terminal runs the program it was spawned with.
    #[default]
    None,
    /// Typed, not seen running yet.
    Starting,
    Running,
    /// The agent is gone; the shell is left.
    Exited,
}

struct Inner {
    id: TerminalId,
    agent_phase: Mutex<AgentPhase>,
    /// Claude Code was seen running under the child (see [`TerminalHandle::set_claude_seen`]).
    claude_seen: AtomicBool,
    spec: SpawnSpec,
    /// Started as a shell that waits for commands, not to run one.
    plain_shell: bool,
    /// A line was ended in the input: see [`TerminalHandle::at_startup`].
    entered: AtomicBool,
    model: Mutex<TermModel>,
    master: Mutex<Option<Box<dyn MasterPty + Send>>>,
    writer: model::SharedWriter,
    /// Behind `writer`, to keep a paste's place.
    input: input::WeakInput,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    exit: Mutex<Option<u32>>,
    /// Set by [`TerminalHandle::kill`] while the child still ran: its exit status is Kiln's doing.
    killed: AtomicBool,
    /// Runs once, before that kill.
    on_kill: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    subscribers: Mutex<Vec<flume::Sender<()>>>,
    pending_wake: AtomicBool,
    generation: AtomicU64,
    /// A view has given the terminal its size at least once.
    sized: AtomicBool,
    /// When the user last typed or pasted into this terminal (see [`TerminalHandle::write_user`]).
    text_inputs: Mutex<Vec<TextInput>>,
    /// Process ID of the child.
    pid: Option<u32>,
    /// The child is PowerShell, whose process folder does not follow `Set-Location`.
    powershell: bool,
    /// The last folder the shell reported (`OSC 9;9` or `OSC 7`).
    reported_cwd: Mutex<Option<PathBuf>>,
    /// What the program's output said about needing the user, until taken.
    signals: Mutex<Vec<Signal>>,
    /// The program sends status reports, so its bells add nothing.
    reports_status: AtomicBool,
    /// A `run-watch` thread runs. Changed only with the model locked.
    watching: AtomicBool,
    idle_check_every: Duration,
}

/// How often a run in front is looked at, and how often the process list is read for one it
/// never showed.
const WATCH_EVERY: Duration = Duration::from_millis(500);
const IDLE_CHECK_EVERY: Duration = Duration::from_secs(5);

/// Signals kept until [`TerminalHandle::take_signals`]; older ones are dropped.
const MAX_SIGNALS: usize = 32;

impl Inner {
    /// Feeds output to the emulator, noting what it says about needing the user. A status
    /// query is answered where it stands, so the answer precedes the reply to whatever query
    /// follows it (programs send one to learn that no answer is coming).
    fn feed(self: &Arc<Self>, scanner: &mut StatusScanner, bytes: &[u8]) {
        let found = scanner.feed(bytes);
        self.reports_status
            .store(scanner.reports_status(), Ordering::Release);
        for (_, what) in &found {
            if let Found::Signal(signal) = *what {
                let mut signals = self.signals.lock();
                signals.push(signal);
                if signals.len() > MAX_SIGNALS {
                    signals.remove(0);
                }
            }
        }
        let claude = self.claude_runs();
        let mut model = self.model.lock();
        model.feed_scanned(bytes, &found, claude, Instant::now(), || {
            if let Some(w) = self.writer.lock().as_mut() {
                let _ = w.write_all(STATUS_QUERY_REPLY);
                let _ = w.flush();
            }
        });
        if model.watch() != Watch::Nothing && !self.watching.swap(true, Ordering::AcqRel) {
            let weak = Arc::downgrade(self);
            let spawned = std::thread::Builder::new()
                .name(format!("run-watch-{}", self.id.0))
                .spawn(move || watch_run(&weak));
            if spawned.is_err() {
                self.watching.store(false, Ordering::Release);
            }
        }
    }

    /// Typed by Kiln, or seen in the process list.
    fn claude_runs(&self) -> bool {
        let typed = matches!(
            *self.agent_phase.lock(),
            AgentPhase::Starting | AgentPhase::Running
        );
        typed || self.claude_seen.load(Ordering::Acquire)
    }

    /// Runs `f` on the emulator and wakes the views if it swapped screens.
    fn change_screen(&self, f: impl FnOnce(&mut TermModel)) {
        let swapped = {
            let mut model = self.model.lock();
            let before = model.screen_epoch();
            f(&mut model);
            model.screen_epoch() != before
        };
        if swapped {
            self.generation.fetch_add(1, Ordering::Relaxed);
            self.wake();
        }
    }

    fn wake(&self) {
        if !self.pending_wake.swap(true, Ordering::AcqRel) {
            self.subscribers.lock().retain(|tx| tx.send(()).is_ok());
        }
    }
}

/// Changes the front screen when no output will: an unconfirmed run that stays silent, and a
/// run killed before the process list ever showed it, in a shell that reports no prompt. Ends
/// once no run is in front or the process list has shown Claude, which then ends the run.
///
/// At `idle = if !table.has_claude(pid) && …`: Twice in a row: a single reading can miss a process
/// that is just starting.
fn watch_run(weak: &Weak<Inner>) {
    let mut next_read = Instant::now();
    let mut idle = 0;
    loop {
        std::thread::sleep(WATCH_EVERY);
        let Some(inner) = weak.upgrade() else { return };
        let now = Instant::now();
        let (since, confirm_within) = {
            let model = inner.model.lock();
            let since = match model.watch() {
                Watch::Run(since) if !inner.claude_seen.load(Ordering::Acquire) => Some(since),
                Watch::Unconfirmed(_) => None,
                Watch::Run(_) | Watch::Nothing => {
                    inner.watching.store(false, Ordering::Release);
                    return;
                }
            };
            (since, model.confirm_within)
        };
        let Some(since) = since else {
            let claude = inner.claude_runs();
            inner.change_screen(|m| {
                if claude {
                    m.confirm_run();
                }
                m.buffer_unconfirmed(&[], now);
            });
            continue;
        };
        let alive = inner.exit.lock().is_none();
        let Some(pid) = inner.pid.filter(|_| alive) else {
            continue;
        };
        if now < since + confirm_within || now < next_read {
            continue;
        }
        next_read = now + inner.idle_check_every;
        let table = ProcessTable::read(&[pid]);
        idle = if !table.has_claude(pid) && table.children(pid).is_empty() {
            idle + 1
        } else {
            0
        };
        if idle >= 2 {
            inner.change_screen(|m| m.shell_idle(since));
            idle = 0;
        }
    }
}

fn pty_size(size: GridSize) -> PtySize {
    PtySize {
        rows: size.lines.min(u16::MAX as usize) as u16,
        cols: size.cols.min(u16::MAX as usize) as u16,
        pixel_width: 0,
        pixel_height: 0,
    }
}

impl Inner {
    /// Stops the child.
    ///
    /// At `if cfg!(windows)`: A starting ConPTY waits for the answer to its cursor query, and spins
    /// forever if its input closes first (a close, or Kiln quitting, right after a spawn). Answer
    /// it now; a running one passes this to a child that is already dead.
    fn hang_up(&self) {
        let _ = self.killer.lock().kill();
        if cfg!(windows)
            && let Some(mut writer) = self.writer.try_lock()
            && let Some(w) = writer.as_mut()
        {
            let _ = w.write_all(b"\x1b[1;1R");
            let _ = w.flush();
        }
    }

    fn resize_pty(&self, size: GridSize) {
        if let Some(master) = self.master.lock().as_ref() {
            let _ = master.resize(pty_size(size));
        }
    }
}

impl Drop for Inner {
    /// At `if let Some(master) = self.master.get_mut().take()`: Closing a ConPTY blocks until
    /// conhost has exited, which on Windows 10 can take forever while it is still starting. Never
    /// make the caller (the UI thread) wait for it.
    ///
    /// At `drop(writer);`: The input stays open until the ConPTY is gone.
    fn drop(&mut self) {
        self.hang_up();
        if let Some(master) = self.master.get_mut().take() {
            let writer = Arc::clone(&self.writer);
            let _ = std::thread::Builder::new()
                .name(format!("pty-close-{}", self.id.0))
                .spawn(move || {
                    drop(master);
                    drop(writer);
                });
        }
    }
}

/// Shared, window-independent view of one terminal. Cheap to clone.
#[derive(Clone)]
pub struct TerminalHandle(Arc<Inner>);

impl TerminalHandle {
    /// At `let args = powershell_args(&program, …`: PowerShell is asked to report its folder from
    /// its prompt (see [`crate::folders`]).
    ///
    /// At `let mut resend_size = cfg!(windows);`: ConPTY (seen on Windows 10) drops a resize sent
    /// while it is still starting and keeps the old width. Its first output shows it is up: send
    /// the size again.
    ///
    /// At `if cfg!(windows)`: A ConPTY being closed waits for its output to be read.
    ///
    /// At `let weak = Arc::downgrade(&inner);`: Waiting on its own thread (not polling `try_wait`)
    /// keeps the child out of the lock path, so `kill` never blocks and ConPTY's late EOF cannot
    /// hide an exit.
    fn spawn(
        id: TerminalId,
        spec: SpawnSpec,
        scrollback: usize,
        timers: RunTimers,
    ) -> Result<Self> {
        let err = |what: &str, e: &dyn std::fmt::Display| Error::Terminal(format!("{what}: {e}"));
        let size = spec.size;
        let pair = native_pty_system()
            .openpty(pty_size(size))
            .map_err(|e| err("cannot open a pty", &e))?;
        let (program, args) = match &spec.program {
            Some(p) => (p.clone(), spec.args.clone()),
            None => {
                let shell = default_shell();
                let args = if spec.args.is_empty() {
                    shell.args
                } else {
                    spec.args.clone()
                };
                (shell.program, args)
            }
        };
        let plain_shell = is_plain_shell(&program, &args);
        let args = powershell_args(&program, &args).unwrap_or(args);
        let mut cmd = CommandBuilder::new(&program);
        cmd.args(&args);
        set_env(&mut cmd, &spec);
        let cwd = spec
            .cwd
            .clone()
            .filter(|p| p.is_dir())
            .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from));
        if let Some(cwd) = cwd {
            cmd.cwd(cwd);
        }
        let mut child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| err(&format!("cannot start {program}"), &e))?;
        drop(pair.slave);
        let killer = child.clone_killer();
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| err("cannot read the pty", &e))?;
        let pty_writer = pair
            .master
            .take_writer()
            .map_err(|e| err("cannot write the pty", &e))?;

        let mut model = TermModel::new(size, scrollback);
        model.confirm_within = timers.confirm_within;
        let pty_input = input::PtyInput::new(pty_writer);
        let input = pty_input.downgrade();
        *model.writer().lock() = Some(Box::new(pty_input));
        let writer = model.writer();
        let inner = Arc::new(Inner {
            id,
            agent_phase: Mutex::default(),
            claude_seen: AtomicBool::new(false),
            idle_check_every: timers.idle_check_every,
            spec,
            plain_shell,
            entered: AtomicBool::new(false),
            model: Mutex::new(model),
            master: Mutex::new(Some(pair.master)),
            writer,
            input,
            killer: Mutex::new(killer),
            exit: Mutex::new(None),
            killed: AtomicBool::new(false),
            on_kill: Mutex::new(None),
            subscribers: Mutex::new(Vec::new()),
            pending_wake: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            sized: AtomicBool::new(false),
            text_inputs: Mutex::new(Vec::new()),
            pid: child.process_id(),
            powershell: is_powershell(&program),
            reported_cwd: Mutex::new(None),
            signals: Mutex::default(),
            reports_status: AtomicBool::new(false),
            watching: AtomicBool::new(false),
        });

        let weak = Arc::downgrade(&inner);
        std::thread::Builder::new()
            .name(format!("pty-reader-{}", id.0))
            .spawn(move || {
                let mut buf = vec![0u8; 64 * 1024];
                let mut resend_size = cfg!(windows);
                let mut reports = ReportScanner::default();
                let mut status = StatusScanner::default();
                loop {
                    let n = match reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    let Some(inner) = weak.upgrade() else {
                        if cfg!(windows) {
                            continue;
                        }
                        break;
                    };
                    inner.feed(&mut status, &buf[..n]);
                    if let Some(dir) = reports.feed(&buf[..n]) {
                        *inner.reported_cwd.lock() = Some(dir);
                    }
                    if std::mem::take(&mut resend_size) {
                        let now = inner.model.lock().size();
                        if now != inner.spec.size {
                            inner.resize_pty(now);
                        }
                    }
                    inner.generation.fetch_add(1, Ordering::Relaxed);
                    inner.wake();
                }
                if let Some(inner) = weak.upgrade() {
                    inner.wake();
                }
            })
            .map_err(|e| err("cannot start the reader thread", &e))?;

        let weak = Arc::downgrade(&inner);
        std::thread::Builder::new()
            .name(format!("pty-wait-{}", id.0))
            .spawn(move || {
                let code = child.wait().map(|s| s.exit_code()).unwrap_or(u32::MAX);
                if let Some(inner) = weak.upgrade() {
                    *inner.exit.lock() = Some(code);
                    inner.wake();
                }
            })
            .map_err(|e| err("cannot start the wait thread", &e))?;
        Ok(Self(inner))
    }

    pub fn id(&self) -> TerminalId {
        self.0.id
    }

    /// The spec this terminal was started with.
    pub fn spec(&self) -> &SpawnSpec {
        &self.0.spec
    }

    pub fn agent_phase(&self) -> AgentPhase {
        *self.0.agent_phase.lock()
    }

    /// Whether Claude Code runs in the terminal now: typed by Kiln, or seen in the process list.
    pub fn runs_claude(&self) -> bool {
        self.is_alive() && self.0.claude_runs()
    }

    /// Records whether the process list shows Claude Code here, however it was started.
    pub fn set_claude_seen(&self, seen: bool) {
        let before = self.0.claude_seen.swap(seen, Ordering::AcqRel);
        self.0
            .change_screen(|m| m.claude_listed(before, seen, Instant::now()));
    }

    /// The Claude about to be typed here was started with full output (ADR-0034).
    pub fn set_full_output(&self) {
        self.0.model.lock().set_full_output(true);
    }

    pub(crate) fn set_agent_phase(&self, phase: AgentPhase) {
        *self.0.agent_phase.lock() = phase;
        if phase == AgentPhase::Exited {
            self.0.change_screen(TermModel::agent_gone);
        }
    }

    /// Bumps whenever new output was processed.
    pub fn generation(&self) -> u64 {
        self.0.generation.load(Ordering::Relaxed)
    }

    /// Runs `f` with the emulator locked.
    pub fn with_model<R>(&self, f: impl FnOnce(&mut TermModel) -> R) -> R {
        f(&mut self.0.model.lock())
    }

    /// A GPUI-free description of what to draw (see [`snapshot::Snapshot`]).
    pub fn snapshot(&self, include_above: bool, pal: &colors::Palette) -> snapshot::Snapshot {
        self.with_model(|m| snapshot::snapshot(m, include_above, pal))
    }

    /// Process ID of the child; `None` once it has exited (the ID may then be reused).
    pub fn live_pid(&self) -> Option<u32> {
        self.0.pid.filter(|_| self.is_alive())
    }

    /// The last folder the shell reported about itself.
    pub fn reported_cwd(&self) -> Option<PathBuf> {
        self.0.reported_cwd.lock().clone()
    }

    /// This terminal's folders in `table`, which must have been read with its
    /// [`live_pid`](Self::live_pid). Empty once the child has exited.
    pub fn folders_in(&self, table: &ProcessTable) -> Folders {
        match self.live_pid() {
            Some(pid) => table.folders(pid, self.reported_cwd(), self.0.powershell),
            None => Folders::default(),
        }
    }

    /// The folder the shell is in now. Reads the process list: call it off the UI thread.
    pub fn current_folder(&self) -> Option<PathBuf> {
        let pids: Vec<u32> = self.live_pid().into_iter().collect();
        self.folders_in(&ProcessTable::read(&pids)).current
    }

    /// Whether signals wait to be taken.
    pub fn has_signals(&self) -> bool {
        !self.0.signals.lock().is_empty()
    }

    /// What the program said about needing the user since the last call, oldest first.
    pub fn take_signals(&self) -> Vec<Signal> {
        std::mem::take(&mut *self.0.signals.lock())
    }

    /// The program sends status reports (`OSC 7501`), so its bells and its hook events add
    /// nothing.
    pub fn reports_status(&self) -> bool {
        self.0.reports_status.load(Ordering::Acquire)
    }

    pub fn title(&self) -> Option<String> {
        self.0.model.lock().title()
    }

    /// Exit code once the child has exited. The terminal stays readable afterwards.
    pub fn exit_status(&self) -> Option<u32> {
        *self.0.exit.lock()
    }

    pub fn is_alive(&self) -> bool {
        self.exit_status().is_none()
    }

    /// In the order of the calls. More than 16 KB leaves on another thread and returns at once.
    pub fn write(&self, bytes: &[u8]) {
        if bytes.iter().any(|b| matches!(b, b'\r' | b'\n')) {
            self.0.entered.store(true, Ordering::Release);
        }
        if let Some(w) = self.0.writer.lock().as_mut() {
            let _ = w.write_all(bytes);
            let _ = w.flush();
        }
    }

    /// A shell in which no line was ever entered: what runs under it comes from its startup
    /// files, not from anyone using it.
    pub fn at_startup(&self) -> bool {
        self.0.plain_shell && !self.0.entered.load(Ordering::Acquire)
    }

    /// Writes what the user typed (keyboard, IME). A key that can put text in an input box (a
    /// printable character, not Enter, Tab, Esc, arrows, Backspace or a Ctrl/Alt combination) is
    /// noted with its time. Everything else (mouse and focus reports, wheel keys, programmatic
    /// writes such as a delivered review finding) goes through [`write`](Self::write) and does not
    /// count as the user typing.
    pub fn write_user(&self, bytes: &[u8]) {
        if let Some(chars) = typed_chars(bytes) {
            self.note_text_input(chars);
        }
        self.with_model(TermModel::user_input);
        self.write(bytes);
    }

    /// Records that the user just typed or pasted `chars` characters of text.
    pub fn note_text_input(&self, chars: u32) {
        let mut v = self.0.text_inputs.lock();
        v.push(TextInput {
            at: time::OffsetDateTime::now_utc(),
            chars: chars.max(1),
        });
        if v.len() > MAX_TEXT_INPUTS {
            v.remove(0);
        }
    }

    /// The user's recent text input, oldest first (at most [`MAX_TEXT_INPUTS`] entries).
    pub fn text_inputs(&self) -> Vec<TextInput> {
        self.0.text_inputs.lock().clone()
    }

    /// Writes pasted text by the user, bracketed when the program asked for it.
    pub fn paste(&self, text: &str) {
        self.note_text_input(u32::try_from(text.chars().count()).unwrap_or(u32::MAX));
        let bracketed = self.with_model(|m| {
            m.user_input();
            m.mode().contains(TermMode::BRACKETED_PASTE)
        });
        self.write(&keys::paste_bytes(text, bracketed, self.runs_claude()));
    }

    pub fn resize(&self, size: GridSize) {
        if size.cols == 0 || size.lines == 0 {
            return;
        }
        let changed = self.with_model(|m| {
            let changed = m.size() != size;
            m.resize(size);
            changed
        });
        if changed {
            self.0.resize_pty(size);
        }
        self.0.sized.store(true, Ordering::Release);
    }

    /// Tells the terminal's foreground processes to read its size again. A shell that was still
    /// starting when the size changed can miss the signal and keep wrapping at the old width.
    /// Nothing to do on Windows, where the size is not announced by a signal.
    ///
    /// At `let _ = kill_process_group(group, Signal::WINCH);`: Best effort: the group may be gone
    /// already.
    pub(crate) fn announce_size(&self) {
        #[cfg(unix)]
        {
            use rustix::process::{Pid, Signal, kill_process_group};
            let group = self
                .0
                .master
                .lock()
                .as_ref()
                .and_then(|master| master.process_group_leader())
                .and_then(Pid::from_raw);
            if let Some(group) = group {
                let _ = kill_process_group(group, Signal::WINCH);
            }
        }
    }

    /// Whether [`Self::resize`] has run: until then the size is [`SpawnSpec::size`], a guess.
    pub(crate) fn is_sized(&self) -> bool {
        self.0.sized.load(Ordering::Acquire)
    }

    /// Stops the child. The terminal stays readable until it is closed in the service.
    pub fn kill(&self) {
        if self.is_alive() {
            self.0.killed.store(true, Ordering::Release);
            let hook = self.0.on_kill.lock().take();
            if let Some(hook) = hook {
                hook();
            }
        }
        self.0.hang_up();
    }

    /// True when Kiln stopped the child (closed the terminal, or quit). The exit status is then
    /// non-zero on every OS (Windows: the process is terminated with 1; Unix: SIGHUP), and says
    /// nothing about how the program did.
    pub fn killed_by_kiln(&self) -> bool {
        self.0.killed.load(Ordering::Acquire)
    }

    /// Runs `f` on the calling thread when [`kill`](Self::kill) finds the child still running,
    /// before stopping it. One hook per terminal.
    pub fn on_kill(&self, f: impl FnOnce() + Send + 'static) {
        *self.0.on_kill.lock() = Some(Box::new(f));
    }

    /// Receiver that gets a unit message (coalesced) when output arrives, the title changes
    /// or the child exits. Call [`TerminalHandle::ack_wake`] after handling one.
    ///
    /// At `self.0.pending_wake.store(false, …`: A new subscriber must not be starved by a wake-up
    /// nobody acknowledged.
    pub fn subscribe(&self) -> flume::Receiver<()> {
        let (tx, rx) = flume::unbounded();
        self.0.subscribers.lock().push(tx);
        self.0.pending_wake.store(false, Ordering::Release);
        rx
    }

    /// Re-arms wake-ups; call after handling a received notification.
    pub fn ack_wake(&self) {
        self.0.pending_wake.store(false, Ordering::Release);
    }

    /// Polls until `pred` holds or `timeout` elapses.
    pub fn wait_for(&self, timeout: Duration, pred: impl Fn(&TermModel) -> bool) -> bool {
        let start = Instant::now();
        while start.elapsed() < timeout {
            if self.with_model(|m| pred(m)) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        false
    }

    /// Polls until the child has exited or `timeout` elapses.
    pub fn wait_exit(&self, timeout: Duration) -> Option<u32> {
        let start = Instant::now();
        while start.elapsed() < timeout {
            if let Some(code) = self.exit_status() {
                return Some(code);
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        self.exit_status()
    }
}

struct ServiceInner {
    terminals: Mutex<HashMap<TerminalId, TerminalHandle>>,
    next_id: AtomicU64,
    scrollback: usize,
    timers: RunTimers,
}

/// Owns all terminals of the process. Cheap to clone; clones share the same terminals.
#[derive(Clone)]
pub struct TerminalService(Arc<ServiceInner>);

impl Default for TerminalService {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Debug)]
pub struct RunTimers {
    pub confirm_within: Duration,
    pub idle_check_every: Duration,
}

impl Default for RunTimers {
    fn default() -> Self {
        Self {
            confirm_within: CONFIRM_WITHIN,
            idle_check_every: IDLE_CHECK_EVERY,
        }
    }
}

impl TerminalService {
    pub fn new() -> Self {
        Self::with_scrollback(DEFAULT_SCROLLBACK)
    }

    pub fn with_run_timers(timers: RunTimers) -> Self {
        Self::build(DEFAULT_SCROLLBACK, timers)
    }

    pub fn with_scrollback(scrollback: usize) -> Self {
        Self::build(scrollback, RunTimers::default())
    }

    fn build(scrollback: usize, timers: RunTimers) -> Self {
        Self(Arc::new(ServiceInner {
            terminals: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            scrollback,
            timers,
        }))
    }

    pub fn spawn(&self, spec: SpawnSpec) -> Result<TerminalId> {
        let id = TerminalId(self.0.next_id.fetch_add(1, Ordering::Relaxed));
        let handle = TerminalHandle::spawn(id, spec, self.0.scrollback, self.0.timers)?;
        self.0.terminals.lock().insert(id, handle);
        Ok(id)
    }

    pub fn get(&self, id: TerminalId) -> Option<TerminalHandle> {
        self.0.terminals.lock().get(&id).cloned()
    }

    /// Kills the terminal and forgets it. Returns false for an unknown ID.
    pub fn close(&self, id: TerminalId) -> bool {
        let handle = self.0.terminals.lock().remove(&id);
        if let Some(h) = &handle {
            h.kill();
        }
        handle.is_some()
    }

    pub fn close_all(&self) {
        let all: Vec<_> = self.0.terminals.lock().drain().map(|(_, h)| h).collect();
        for h in all {
            h.kill();
        }
    }

    /// IDs of all open terminals (exited ones included), in creation order.
    pub fn ids(&self) -> Vec<TerminalId> {
        let mut ids: Vec<_> = self.0.terminals.lock().keys().copied().collect();
        ids.sort();
        ids
    }

    pub fn len(&self) -> usize {
        self.0.terminals.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
