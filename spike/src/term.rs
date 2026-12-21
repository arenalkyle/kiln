//! Window-independent terminal: pty + alacritty `Term`. Views only hold a
//! cloned [`TerminalHandle`]; dropping the last handle kills the child.

use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::Processor;
use anyhow::{Context as _, Result};
use parking_lot::Mutex;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};

pub const DEFAULT_SCROLLBACK: usize = 20_000;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct TerminalId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridSize {
    pub cols: usize,
    pub lines: usize,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.lines
    }
    fn screen_lines(&self) -> usize {
        self.lines
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

type SharedWriter = Arc<Mutex<Option<Box<dyn Write + Send>>>>;

/// Routes alacritty events: replies to queries go back to the pty.
#[derive(Clone)]
pub struct Listener {
    writer: SharedWriter,
    title: Arc<Mutex<Option<String>>>,
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        match event {
            Event::PtyWrite(s) => {
                if let Some(w) = self.writer.lock().as_mut() {
                    let _ = w.write_all(s.as_bytes());
                    let _ = w.flush();
                }
            }
            Event::Title(t) => *self.title.lock() = Some(t),
            Event::ResetTitle => *self.title.lock() = None,
            _ => {}
        }
    }
}

/// The emulator state, usable without any pty (unit tests, replay).
pub struct TermModel {
    term: Term<Listener>,
    parser: Processor,
    size: GridSize,
    writer: SharedWriter,
    title: Arc<Mutex<Option<String>>>,
}

impl TermModel {
    pub fn new(size: GridSize, scrollback: usize) -> Self {
        let writer: SharedWriter = Arc::new(Mutex::new(None));
        let title = Arc::new(Mutex::new(None));
        let listener = Listener {
            writer: writer.clone(),
            title: title.clone(),
        };
        let config = Config {
            scrolling_history: scrollback,
            ..Config::default()
        };
        Self {
            term: Term::new(config, &size, listener),
            parser: Processor::new(),
            size,
            writer,
            title,
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
    }

    pub fn resize(&mut self, size: GridSize) {
        if size != self.size {
            self.size = size;
            self.term.resize(size);
        }
    }

    pub fn size(&self) -> GridSize {
        self.size
    }

    pub fn term(&self) -> &Term<Listener> {
        &self.term
    }

    pub fn mode(&self) -> TermMode {
        *self.term.mode()
    }

    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    /// Lines of scrollback currently stored.
    pub fn history_size(&self) -> usize {
        self.term.grid().history_size()
    }

    pub fn scroll_lines(&mut self, delta: i32) {
        self.term.scroll_display(Scroll::Delta(delta));
    }

    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    pub fn title(&self) -> Option<String> {
        self.title.lock().clone()
    }

    /// Text of grid line `line` (negative = history), trailing blanks trimmed.
    pub fn line_text(&self, line: i32) -> String {
        let grid = self.term.grid();
        let mut s: String = (0..self.size.cols)
            .map(|c| grid[Point::new(Line(line), Column(c))].c)
            .collect();
        s.truncate(s.trim_end().len());
        s
    }

    /// Text of the first visible row, honouring `display_offset`.
    pub fn visible_top_line(&self) -> String {
        self.line_text(-(self.display_offset() as i32))
    }

    /// Whether any visible row has exactly this (trimmed) text.
    pub fn screen_has_line(&self, wanted: &str) -> bool {
        (0..self.size.lines as i32)
            .any(|l| self.line_text(l - self.display_offset() as i32) == wanted)
    }
}

#[derive(Clone, Debug)]
pub struct ShellSpec {
    pub program: String,
    pub args: Vec<String>,
}

fn on_path(exe: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(exe).is_file()))
        .unwrap_or(false)
}

/// Default system shell: pwsh/powershell/cmd on Windows, `$SHELL` elsewhere.
pub fn default_shell() -> ShellSpec {
    if cfg!(windows) {
        for (exe, args) in [
            ("pwsh.exe", vec!["-NoLogo"]),
            ("powershell.exe", vec!["-NoLogo"]),
        ] {
            if on_path(exe) {
                return ShellSpec {
                    program: exe.into(),
                    args: args.into_iter().map(String::from).collect(),
                };
            }
        }
        ShellSpec {
            program: "cmd.exe".into(),
            args: vec![],
        }
    } else {
        let program = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
        // macOS terminals start login shells (kyle-hub ADR-0013); harmless on Linux.
        ShellSpec {
            program,
            args: vec!["-l".into()],
        }
    }
}

struct Inner {
    id: TerminalId,
    model: Mutex<TermModel>,
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: SharedWriter,
    child: Mutex<Box<dyn Child + Send + Sync>>,
    subscribers: Mutex<Vec<flume::Sender<()>>>,
    pending_wake: AtomicBool,
    generation: AtomicU64,
}

impl Drop for Inner {
    fn drop(&mut self) {
        let _ = self.child.lock().kill();
    }
}

/// Shared, window-independent terminal.
#[derive(Clone)]
pub struct TerminalHandle(Arc<Inner>);

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

impl TerminalHandle {
    pub fn spawn(shell: &ShellSpec, size: GridSize, scrollback: usize) -> Result<Self> {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: size.lines as u16,
                cols: size.cols as u16,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("open pty")?;
        let mut cmd = CommandBuilder::new(&shell.program);
        cmd.args(&shell.args);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
            cmd.cwd(home);
        }
        let child = pair.slave.spawn_command(cmd).context("spawn shell")?;
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().context("pty reader")?;
        let pty_writer = pair.master.take_writer().context("pty writer")?;

        let model = TermModel::new(size, scrollback);
        *model.writer.lock() = Some(pty_writer);
        let writer = model.writer.clone();
        let inner = Arc::new(Inner {
            id: TerminalId(NEXT_ID.fetch_add(1, Ordering::Relaxed)),
            model: Mutex::new(model),
            master: Mutex::new(pair.master),
            writer,
            child: Mutex::new(child),
            subscribers: Mutex::new(Vec::new()),
            pending_wake: AtomicBool::new(false),
            generation: AtomicU64::new(0),
        });

        let weak = Arc::downgrade(&inner);
        std::thread::Builder::new()
            .name("pty-reader".into())
            .spawn(move || {
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    let n = match reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    let Some(inner) = weak.upgrade() else { break };
                    inner.model.lock().feed(&buf[..n]);
                    inner.generation.fetch_add(1, Ordering::Relaxed);
                    inner.wake();
                }
                if let Some(inner) = weak.upgrade() {
                    inner.wake();
                }
            })
            .context("spawn reader thread")?;
        Ok(Self(inner))
    }

    pub fn id(&self) -> TerminalId {
        self.0.id
    }

    /// True when both handles refer to the same terminal.
    pub fn same_as(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Bumps whenever new output was processed.
    pub fn generation(&self) -> u64 {
        self.0.generation.load(Ordering::Relaxed)
    }

    /// Runs `f` with the emulator locked.
    pub fn with_model<R>(&self, f: impl FnOnce(&mut TermModel) -> R) -> R {
        f(&mut self.0.model.lock())
    }

    pub fn is_alive(&self) -> bool {
        matches!(self.0.child.lock().try_wait(), Ok(None))
    }

    pub fn write(&self, bytes: &[u8]) {
        if let Some(w) = self.0.writer.lock().as_mut() {
            let _ = w.write_all(bytes);
            let _ = w.flush();
        }
    }

    pub fn resize(&self, size: GridSize) {
        if size.cols == 0 || size.lines == 0 {
            return;
        }
        let changed = {
            let mut m = self.0.model.lock();
            let changed = m.size() != size;
            m.resize(size);
            changed
        };
        if changed {
            let _ = self.0.master.lock().resize(PtySize {
                rows: size.lines as u16,
                cols: size.cols as u16,
                pixel_width: 0,
                pixel_height: 0,
            });
        }
    }

    /// Receiver that gets a unit message (coalesced) when output arrives.
    pub fn subscribe(&self) -> flume::Receiver<()> {
        let (tx, rx) = flume::unbounded();
        self.0.subscribers.lock().push(tx);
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
}

impl Inner {
    fn wake(&self) {
        if !self.pending_wake.swap(true, Ordering::AcqRel) {
            self.subscribers.lock().retain(|tx| tx.send(()).is_ok());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrollback_stays_put_while_streaming() {
        let mut m = TermModel::new(
            GridSize {
                cols: 80,
                lines: 24,
            },
            50_000,
        );
        for i in 0..200 {
            m.feed(format!("line {i}\r\n").as_bytes());
        }
        m.scroll_lines(40);
        assert_eq!(m.display_offset(), 40);
        let top = m.visible_top_line();
        assert!(top.starts_with("line "), "got {top:?}");
        let hist_before = m.history_size();

        for i in 200..12_500 {
            m.feed(format!("line {i}\r\n").as_bytes());
        }
        assert_eq!(m.visible_top_line(), top, "viewport must not move");
        assert!(m.display_offset() > 40, "offset tracks growing history");
        assert!(m.history_size() > hist_before + 12_000);
    }

    #[test]
    fn at_bottom_output_keeps_following() {
        let mut m = TermModel::new(
            GridSize {
                cols: 80,
                lines: 24,
            },
            1000,
        );
        for i in 0..100 {
            m.feed(format!("row {i}\r\n").as_bytes());
        }
        assert_eq!(m.display_offset(), 0);
        assert!(m.screen_has_line("row 99"));
    }

    #[test]
    fn spawned_shell_echoes_and_resizes() {
        let t = TerminalHandle::spawn(
            &default_shell(),
            GridSize {
                cols: 100,
                lines: 30,
            },
            1000,
        )
        .expect("spawn");
        assert!(t.is_alive());
        t.write(b"echo kiln-ok\r");
        assert!(
            t.wait_for(Duration::from_secs(30), |m| m.screen_has_line("kiln-ok")),
            "shell did not echo"
        );
        t.resize(GridSize {
            cols: 120,
            lines: 40,
        });
        assert_eq!(
            t.with_model(|m| m.size()),
            GridSize {
                cols: 120,
                lines: 40
            }
        );
        assert!(t.is_alive());
    }
}
