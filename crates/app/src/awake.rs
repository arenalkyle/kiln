//! Keeps the computer awake, the screen free to turn off, while a Claude works, and with a paired
//! phone while something waits for an answer.

use std::time::{Duration, Instant};

use gpui::App;
use kiln_core::cards::CardKind;
use kiln_core::session::SessionState;
use kiln_core::terminal::TerminalId;
use kiln_core::work::Work;

use crate::session_bar::Launch;
use crate::terminal_area::TerminalArea;

/// How long the computer is still kept awake after the last Session stopped working, so that it
/// does not flap between two turns.
const LINGER: Duration = Duration::from_secs(30);

/// Hook state older than this, because polls fail, no longer counts.
const STALE: Duration = Duration::from_secs(30);

/// How long after the last sign of the user a wait for an answer still keeps the computer awake.
const UNSEEN: Duration = Duration::from_secs(12 * 60 * 60);

/// Asks the system to stay awake.
pub trait Holder {
    fn hold(&mut self);
    fn release(&mut self);
    /// Whether what [`Holder::hold`] asked for still stands.
    fn holding(&mut self) -> bool {
        true
    }
}

/// When to hold and release a [`Holder`].
pub struct Awake {
    holder: Box<dyn Holder>,
    held: bool,
    stopped: Option<Instant>,
    /// The last sign of the user; the first check counts as one.
    seen: Option<Instant>,
}

impl Default for Awake {
    fn default() -> Self {
        Self::new(system_holder())
    }
}

impl Awake {
    pub fn new(holder: Box<dyn Holder>) -> Self {
        Self {
            holder,
            held: false,
            stopped: None,
            seen: None,
        }
    }

    #[cfg(test)]
    pub fn held(&self) -> bool {
        self.held
    }

    /// The user did something at `now`, on the computer or on a phone.
    pub fn seen(&mut self, now: Instant) {
        self.seen = Some(now);
    }

    /// Whether something that is `waiting` for an answer still counts at `now`.
    pub fn counts(&mut self, waiting: bool, now: Instant) -> bool {
        let seen = *self.seen.get_or_insert(now);
        waiting && now.saturating_duration_since(seen) < UNSEEN
    }

    /// `working` is whether anything keeps the computer awake at `now`, `enabled` whether any
    /// setting asks for that.
    pub fn update(&mut self, working: bool, enabled: bool, now: Instant) {
        if self.held && !self.holder.holding() {
            self.held = false;
        }
        if !enabled {
            self.release();
        } else if working {
            self.stopped = None;
            if !self.held {
                self.holder.hold();
                self.held = true;
            }
        } else if self.held {
            let stopped = *self.stopped.get_or_insert(now);
            if now.duration_since(stopped) >= LINGER {
                self.release();
            }
        }
    }

    /// Lets go at once.
    pub fn release(&mut self) {
        self.stopped = None;
        if std::mem::take(&mut self.held) {
            self.holder.release();
        }
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        self.release();
    }
}

impl TerminalArea {
    /// What terminal `id` is busy with. Without `fresh` the hooks are left out, as a failing
    /// poll no longer updates them.
    pub fn work(&self, id: TerminalId, fresh: bool) -> Work {
        let claude = self.kind(id) == Launch::Claude;
        let session = self.sessions().iter().find(|s| {
            s.state != SessionState::Ended
                && self.session_terminal(&s.id).is_some_and(|(_, t)| t == id)
        });
        let hooks = session
            .and_then(|s| self.attention().get(&s.id))
            .filter(|a| fresh && a.last_event.is_some());
        let reported = self
            .idle
            .last_signal(id)
            .filter(|_| self.service().get(id).is_some_and(|t| t.reports_status()));
        let child = self.header(id).is_some_and(|h| h.child);
        Work::of(claude, reported, hooks, child)
    }

    /// Whether a decision or a Session waits for the user; a card put aside does not.
    fn awaits_answer(&self) -> bool {
        self.cards()
            .iter()
            .any(|c| c.is_open() && c.kind == CardKind::Decision && !c.put_aside)
            || !crate::ticker_model::without_decisions(self.needs_you()).is_empty()
    }

    /// Holds or releases the computer's sleep as of `now`.
    pub(crate) fn check_awake(&mut self, now: Instant, cx: &App) {
        let fresh = now.duration_since(self.polled_at) <= STALE;
        let settings = self.settings();
        let for_work = settings.as_ref().is_some_and(|s| s.keep_awake);
        let for_phone = settings
            .as_ref()
            .is_some_and(|s| s.phone.on && s.phone.keep_awake)
            && crate::phone::paired(cx);
        let working = for_work
            && (self.ghost_work() > 0
                || self
                    .service()
                    .ids()
                    .into_iter()
                    .any(|id| self.work(id, fresh) == Work::Working));
        // A stale poll says nothing about what still waits.
        let waiting = self
            .awake
            .counts(for_phone && fresh && self.awaits_answer(), now);
        self.awake
            .update(working || waiting, for_work || for_phone, now);
    }
}

/// Tests never ask the real system.
#[cfg(test)]
fn system_holder() -> Box<dyn Holder> {
    struct Deaf;
    impl Holder for Deaf {
        fn hold(&mut self) {}
        fn release(&mut self) {}
    }
    Box::new(Deaf)
}

#[cfg(all(windows, not(test)))]
fn system_holder() -> Box<dyn Holder> {
    Box::new(ExecutionState::default())
}

#[cfg(all(target_os = "macos", not(test)))]
fn system_holder() -> Box<dyn Holder> {
    Box::new(ChildHolder::new(caffeinate(std::process::id())))
}

#[cfg(all(unix, not(target_os = "macos"), not(test)))]
fn system_holder() -> Box<dyn Holder> {
    Box::new(ChildHolder::new(systemd_inhibit()))
}

/// Windows keeps the request per thread, so one thread makes all of them.
#[cfg(all(windows, not(test)))]
#[derive(Default)]
struct ExecutionState {
    thread: Option<std::sync::mpsc::Sender<bool>>,
}

#[cfg(all(windows, not(test)))]
impl ExecutionState {
    /// At `let _ = thread.send(on);`: Fails only without the thread, which was reported above.
    fn set(&mut self, on: bool) {
        let thread = self.thread.get_or_insert_with(|| {
            let (send, receive) = std::sync::mpsc::channel();
            let spawned = std::thread::Builder::new()
                .name("kiln-awake".into())
                .spawn(move || {
                    for on in receive {
                        set_execution_state(on);
                    }
                });
            if let Err(e) = spawned {
                eprintln!("kiln: cannot keep the computer awake: {e}");
            }
            send
        });
        let _ = thread.send(on);
    }
}

#[cfg(all(windows, not(test)))]
impl Holder for ExecutionState {
    fn hold(&mut self) {
        self.set(true);
    }

    fn release(&mut self) {
        self.set(false);
    }
}

#[cfg(all(windows, not(test)))]
fn set_execution_state(on: bool) {
    use windows_sys::Win32::System::Power::{
        ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
    };
    let flags = if on {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    // SAFETY: takes only flags and changes only the calling thread's execution state.
    #[allow(unsafe_code)]
    let previous = unsafe { SetThreadExecutionState(flags) };
    if previous == 0 {
        eprintln!("kiln: Windows refused to keep the computer awake");
    }
}

/// `caffeinate` ends by itself when the process `pid` does.
#[cfg(any(target_os = "macos", test))]
fn caffeinate(pid: u32) -> std::process::Command {
    let mut command = std::process::Command::new("caffeinate");
    command.args(["-i", "-w", &pid.to_string()]);
    command
}

/// `cat` reads the pipe Kiln holds, so it ends when Kiln does, however Kiln ends.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn systemd_inhibit() -> std::process::Command {
    let mut command = std::process::Command::new("systemd-inhibit");
    command.args(["--what=idle:sleep", "--who=Kiln", "--mode=block", "cat"]);
    command
}

/// Holds by running a program for as long as the computer must stay awake.
#[cfg(any(unix, test))]
struct ChildHolder {
    command: std::process::Command,
    child: Option<std::process::Child>,
    reported: bool,
}

#[cfg(any(unix, test))]
impl ChildHolder {
    fn new(command: std::process::Command) -> Self {
        Self {
            command,
            child: None,
            reported: false,
        }
    }
}

#[cfg(any(unix, test))]
impl ChildHolder {
    /// Once, as holding is tried again on every check.
    fn report(&mut self, problem: &dyn std::fmt::Display) {
        if !std::mem::replace(&mut self.reported, true) {
            eprintln!("kiln: cannot keep the computer awake: {problem}");
        }
    }
}

#[cfg(any(unix, test))]
impl Holder for ChildHolder {
    fn hold(&mut self) {
        match self.command.stdin(std::process::Stdio::piped()).spawn() {
            Ok(child) => self.child = Some(child),
            Err(e) => self.report(&e),
        }
    }

    fn holding(&mut self) -> bool {
        let Some(child) = &mut self.child else {
            return false;
        };
        let Ok(Some(status)) = child.try_wait() else {
            return true;
        };
        self.child = None;
        self.report(&format_args!("the program ended early ({status})"));
        false
    }

    /// At `let _ = child.kill();`: Both fail only when it already ended.
    fn release(&mut self) {
        if let Some(mut child) = self.child.take() {
            drop(child.stdin.take());
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::process::{Command, Stdio};
    use std::rc::Rc;

    use super::*;

    #[derive(Clone, Default)]
    struct Fake(Rc<RefCell<Vec<&'static str>>>, Rc<Cell<bool>>);

    impl Holder for Fake {
        fn hold(&mut self) {
            self.0.borrow_mut().push("hold");
        }
        fn release(&mut self) {
            self.0.borrow_mut().push("release");
        }
        fn holding(&mut self) -> bool {
            !self.1.get()
        }
    }

    impl Fake {
        fn calls(&self) -> Vec<&'static str> {
            self.0.borrow().clone()
        }
    }

    fn awake() -> (Awake, Fake, impl Fn(u64) -> Instant) {
        let fake = Fake::default();
        let start = Instant::now();
        (Awake::new(Box::new(fake.clone())), fake, move |secs| {
            start + Duration::from_secs(secs)
        })
    }

    #[test]
    fn holds_once_and_lets_go_after_the_delay() {
        let (mut awake, fake, at) = awake();
        awake.update(false, true, at(0));
        assert!(fake.calls().is_empty());
        awake.update(true, true, at(1));
        awake.update(true, true, at(100));
        awake.update(false, true, at(101));
        awake.update(false, true, at(130));
        assert_eq!(fake.calls(), ["hold"]);
        awake.update(false, true, at(131));
        awake.update(false, true, at(200));
        assert_eq!(fake.calls(), ["hold", "release"]);
    }

    #[test]
    fn work_within_the_delay_starts_it_over() {
        let (mut awake, fake, at) = awake();
        awake.update(true, true, at(0));
        awake.update(false, true, at(10));
        awake.update(true, true, at(30));
        awake.update(false, true, at(50));
        awake.update(false, true, at(79));
        assert_eq!(fake.calls(), ["hold"]);
        awake.update(false, true, at(80));
        assert_eq!(fake.calls(), ["hold", "release"]);
    }

    #[test]
    fn off_never_holds_and_lets_go_at_once() {
        let (mut awake, fake, at) = awake();
        awake.update(true, false, at(0));
        assert!(fake.calls().is_empty());
        awake.update(true, true, at(1));
        awake.update(true, false, at(2));
        assert_eq!(fake.calls(), ["hold", "release"]);
    }

    #[test]
    fn a_wait_counts_for_12_hours_after_the_last_sign_of_the_user() {
        let (mut awake, _, at) = awake();
        let hours = |n: u64| n * 60 * 60;
        assert!(!awake.counts(false, at(0)));
        assert!(awake.counts(true, at(hours(12) - 1)));
        assert!(!awake.counts(true, at(hours(12))));
        awake.seen(at(hours(13)));
        assert!(awake.counts(true, at(hours(25) - 1)));
        assert!(!awake.counts(true, at(hours(25))));
    }

    #[test]
    fn quitting_lets_go_at_once() {
        let (mut awake, fake, at) = awake();
        awake.update(true, true, at(0));
        awake.release();
        drop(awake);
        assert_eq!(fake.calls(), ["hold", "release"]);
    }

    fn args(command: &Command) -> Vec<String> {
        std::iter::once(command.get_program())
            .chain(command.get_args())
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn the_commands_keep_the_system_awake_only() {
        assert_eq!(args(&caffeinate(7)), ["caffeinate", "-i", "-w", "7"]);
        assert_eq!(
            args(&systemd_inhibit()),
            [
                "systemd-inhibit",
                "--what=idle:sleep",
                "--who=Kiln",
                "--mode=block",
                "cat"
            ]
        );
    }

    #[test]
    fn a_missing_program_is_only_reported() {
        let mut holder = ChildHolder::new(Command::new("kiln-no-such-program"));
        holder.hold();
        assert!(!holder.holding() && holder.reported);
        holder.release();
    }

    #[test]
    fn a_program_that_ends_early_is_reaped_and_started_again() {
        let mut holder = ChildHolder::new(helper_process("quitter"));
        holder.hold();
        let started = Instant::now();
        while holder.holding() {
            assert!(started.elapsed() < Duration::from_secs(30), "still runs");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(holder.child.is_none() && holder.reported);

        let fake = Fake::default();
        fake.1.set(true);
        let mut awake = Awake::new(Box::new(fake.clone()));
        awake.update(true, true, started);
        awake.update(true, true, started);
        assert_eq!(fake.calls(), ["hold", "hold"]);
    }

    const HELPER: &str = "KILN_TEST_AWAKE_HELPER";

    /// Not a test by itself: run again as a process of its own, it stands in for Kiln.
    ///
    /// At `let command = Command::new("cat");`: The program `systemd-inhibit` runs; CI may have no
    /// login service to ask.
    #[test]
    fn helper() {
        let Ok(role) = std::env::var(HELPER) else {
            return;
        };
        #[cfg(unix)]
        let _holder = (role == "kiln").then(|| {
            #[cfg(target_os = "macos")]
            let command = caffeinate(std::process::id());
            #[cfg(not(target_os = "macos"))]
            let command = Command::new("cat");
            let mut holder = ChildHolder::new(command);
            holder.hold();
            assert!(holder.child.is_some());
            holder
        });
        if role == "quitter" {
            return;
        }
        println!("ready {role}");
        std::thread::sleep(Duration::from_secs(60));
    }

    fn helper_process(role: &str) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "awake::tests::helper", "--nocapture"])
            .env(HELPER, role)
            .stdout(Stdio::null());
        command
    }

    #[test]
    fn release_ends_the_program() {
        let mut holder = ChildHolder::new(helper_process("sleeper"));
        holder.hold();
        assert!(holder.child.is_some());
        let started = Instant::now();
        holder.release();
        assert!(holder.child.is_none());
        assert!(started.elapsed() < Duration::from_secs(30));
    }

    /// The program shares the helper's output, which therefore ends only when both have.
    #[cfg(unix)]
    #[test]
    fn the_program_ends_when_kiln_is_killed() {
        use std::io::{BufRead, BufReader, Read};

        let mut kiln = helper_process("kiln")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut output = BufReader::new(kiln.stdout.take().unwrap());
        let mut line = String::new();
        while !line.contains("ready") {
            line.clear();
            assert_ne!(output.read_line(&mut line).unwrap(), 0, "no helper");
        }
        kiln.kill().unwrap();
        kiln.wait().unwrap();
        let (ended, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = output.read_to_end(&mut Vec::new());
            let _ = ended.send(());
        });
        wait.recv_timeout(Duration::from_secs(20))
            .expect("the program outlived Kiln");
    }
}
