//! The emulator state (alacritty `Term` plus parser), usable without any pty: unit tests and
//! replay feed it bytes directly.

use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::Processor;
use parking_lot::Mutex;

use super::run_screen::{CONFIRM_WITHIN, RunState};

/// Lines of scrollback kept per terminal.
pub const DEFAULT_SCROLLBACK: usize = 20_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct GridSize {
    pub cols: usize,
    pub lines: usize,
}

impl GridSize {
    pub const DEFAULT: Self = Self {
        cols: 100,
        lines: 30,
    };
}

impl Default for GridSize {
    fn default() -> Self {
        Self::DEFAULT
    }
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

pub(crate) type SharedWriter = Arc<Mutex<Option<Box<dyn Write + Send>>>>;

/// Routes alacritty events: replies to terminal queries go back to the pty, titles are kept.
#[derive(Clone)]
pub struct Listener {
    writer: SharedWriter,
    title: Arc<Mutex<Option<String>>>,
    /// Set while output is replayed: its queries were answered the first time.
    pub(super) muted: Arc<AtomicBool>,
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        match event {
            Event::PtyWrite(s) if !self.muted.load(Ordering::Relaxed) => {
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

pub struct TermModel {
    /// The screen in front.
    pub(super) term: Term<Listener>,
    pub(super) parser: Processor,
    pub(super) size: GridSize,
    pub(super) scrollback: usize,
    pub(super) listener: Listener,
    /// The screen that is not in front, if a run has its own (see `run_screen`).
    pub(super) run: RunState,
    /// The text the selection was made on (see `select`).
    pub(super) picked: Option<String>,
    /// What a folded view shows of `picked`, when that is less.
    pub(super) shown: Option<String>,
    /// The open parts of a Claude that prints in full (see `fold`); `None` folds nothing.
    pub(super) fold: Option<std::collections::HashSet<i64>>,
    /// The boxes of opened parts, by part (see `fold_box`).
    pub(super) boxes: std::collections::HashMap<i64, super::fold_box::Boxed>,
    pub(super) epoch: u64,
    /// See [`Self::claude_left`].
    pub(super) left: bool,
    /// The process list, not a marker, ended the run: it may have been wrong.
    pub(super) left_by_list: bool,
    pub(super) confirm_within: Duration,
    outputs: u64,
}

pub(super) fn new_term(size: GridSize, scrollback: usize, listener: Listener) -> Term<Listener> {
    let config = Config {
        scrolling_history: scrollback,
        ..Config::default()
    };
    Term::new(config, &size, listener)
}

impl TermModel {
    pub fn new(size: GridSize, scrollback: usize) -> Self {
        let listener = Listener {
            writer: Arc::new(Mutex::new(None)),
            title: Arc::new(Mutex::new(None)),
            muted: Arc::new(AtomicBool::new(false)),
        };
        Self {
            term: new_term(size, scrollback, listener.clone()),
            parser: Processor::new(),
            size,
            scrollback,
            listener,
            run: RunState::default(),
            picked: None,
            shown: None,
            fold: None,
            boxes: std::collections::HashMap::new(),
            epoch: 0,
            left: false,
            left_by_list: false,
            confirm_within: CONFIRM_WITHIN,
            outputs: 0,
        }
    }

    pub(crate) fn writer(&self) -> SharedWriter {
        self.listener.writer.clone()
    }

    /// Output for the screen in front. The run markers are read by
    /// `feed_scanned`, not here.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.feed_at(bytes, Instant::now());
    }

    pub(super) fn feed_at(&mut self, bytes: &[u8], now: Instant) {
        self.buffer_unconfirmed(bytes, now);
        self.keeping_open(|m| m.parser.advance(&mut m.term, bytes));
        self.drop_stale_selection();
        if !bytes.is_empty() {
            self.outputs += 1;
        }
    }

    pub fn resize(&mut self, size: GridSize) {
        if size != self.size {
            self.reopening(|m| {
                m.size = size;
                m.term.resize(size);
                for other in m.run.parked_mut() {
                    other.resize(size);
                }
            });
            self.drop_stale_selection();
        }
    }

    pub fn size(&self) -> GridSize {
        self.size
    }

    pub fn term(&self) -> &Term<Listener> {
        &self.term
    }

    pub(super) fn term_mut(&mut self) -> &mut Term<Listener> {
        &mut self.term
    }

    pub fn mode(&self) -> TermMode {
        *self.term.mode()
    }

    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    /// Bumps each time another screen comes to the front: offsets, drags and selections made
    /// on the one before do not apply to it.
    pub fn screen_epoch(&self) -> u64 {
        self.epoch
    }

    /// A Claude run ended or paused here and no run has started since: what is in front now is
    /// the shell (or an editor), even while the process list still shows Claude.
    pub fn claude_left(&self) -> bool {
        self.left
    }

    pub fn output_count(&self) -> u64 {
        self.outputs
    }

    /// Lines of scrollback currently stored. A run's screen starts where the shell's cursor
    /// was; the blank rows above that are not counted.
    pub fn history_size(&self) -> usize {
        self.term.grid().history_size() - self.blank_history()
    }

    pub fn scroll_lines(&mut self, delta: i32) {
        self.term.scroll_display(Scroll::Delta(delta));
        let over = self.display_offset().saturating_sub(self.history_size());
        if over > 0 {
            self.term.scroll_display(Scroll::Delta(-(over as i32)));
        }
    }

    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    pub fn title(&self) -> Option<String> {
        self.listener.title.lock().clone()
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

    /// Whether any line, visible or in scrollback, has exactly this (trimmed) text.
    pub fn has_line_anywhere(&self, wanted: &str) -> bool {
        let top = -(self.history_size() as i32);
        (top..self.size.lines as i32).any(|l| self.line_text(l) == wanted)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// At `for (cols, rows) in [(60, 18), (100, 32)]`: A larger text size, then a smaller one, each
    /// with its rows and columns.
    #[test]
    fn a_new_size_keeps_the_scrollback_and_the_scroll_position() {
        let size = |cols, lines| GridSize { cols, lines };
        let mut m = TermModel::new(size(80, 24), 50_000);
        for i in 0..200 {
            m.feed(format!("line {i}\r\n").as_bytes());
        }
        m.scroll_lines(40);
        let lines = m.history_size() + 24;
        let top: usize = m.visible_top_line()[5..].trim().parse().unwrap();
        for (cols, rows) in [(60, 18), (100, 32)] {
            m.resize(size(cols, rows));
            assert_eq!(m.size(), size(cols, rows));
            assert_eq!(m.history_size() + rows, lines, "no line is lost");
            assert!(m.display_offset() > 0, "still scrolled up");
            let now: usize = m.visible_top_line()[5..].trim().parse().unwrap();
            assert!(now.abs_diff(top) <= 8, "top line went from {top} to {now}");
        }
    }

    #[test]
    fn output_is_counted() {
        let mut m = TermModel::new(GridSize::DEFAULT, 100);
        assert_eq!(m.output_count(), 0);
        m.feed(b"a");
        assert_eq!(m.output_count(), 1);
        m.feed(b"");
        assert_eq!(m.output_count(), 1);
        m.resize(GridSize {
            cols: 80,
            lines: 24,
        });
        assert_eq!(m.output_count(), 1);
    }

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
        assert!(m.has_line_anywhere("row 3"));
    }

    #[test]
    fn title_is_tracked() {
        let mut m = TermModel::new(GridSize::default(), 100);
        m.feed(b"\x1b]0;hello\x07");
        assert_eq!(m.title().as_deref(), Some("hello"));
    }
}
