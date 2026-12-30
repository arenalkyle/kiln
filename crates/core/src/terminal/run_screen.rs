//! A Claude Code run gets a screen of its own, so the scrollback holds the run and nothing of
//! the shell. The shell's screen is parked while the run is in front and comes back after it.
//!
//! Private mode 2031 marks the start and the end. Claude Code sets it before it says who it is,
//! so a new run stays unconfirmed until something does: a status report, the process list or
//! Kiln having typed `claude`. An unconfirmed run is undone by replaying its output into the
//! shell's screen, so another program that uses mode 2031 loses nothing.

use std::mem;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::Processor;

use super::model::{GridSize, Listener, TermModel, new_term};
use super::status::Found;

/// How long a run may stay unconfirmed.
pub(super) const CONFIRM_WITHIN: Duration = Duration::from_secs(10);
/// The most output kept to undo an unconfirmed run.
const MAX_UNCONFIRMED: usize = 1024 * 1024;

type Screen = Box<Term<Listener>>;

#[derive(Default)]
pub(super) enum RunState {
    /// The shell's screen is in front; nothing is parked.
    #[default]
    Shell,
    /// The run's screen is in front, not yet known to be Claude's.
    Unconfirmed {
        shell: Screen,
        /// Screen rows above the run's first line.
        lead: usize,
        since: Instant,
        output: Vec<u8>,
        /// A paused run's screen: it comes back only if this run turns out to be Claude.
        paused: Option<(Screen, usize)>,
    },
    /// The run's screen is in front.
    Run {
        shell: Screen,
        lead: usize,
        since: Instant,
    },
    /// The shell's screen is in front; the ended run's is kept in case it was only paused
    /// (external editor, Ctrl+Z).
    Paused { run: Screen, lead: usize },
}

impl RunState {
    /// The screens that are not in front.
    pub(super) fn parked_mut(&mut self) -> impl Iterator<Item = &mut Term<Listener>> {
        let (first, second) = match self {
            Self::Shell => (None, None),
            Self::Unconfirmed { shell, paused, .. } => {
                (Some(shell), paused.as_mut().map(|(run, _)| run))
            }
            Self::Run { shell, .. } => (Some(shell), None),
            Self::Paused { run, .. } => (Some(run), None),
        };
        first.into_iter().chain(second).map(|screen| &mut **screen)
    }
}

/// What can change the front screen with no output to show for it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Watch {
    Nothing,
    /// An unconfirmed run is undone at this time.
    Unconfirmed(Instant),
    /// A run is in front since then.
    Run(Instant),
}

/// Feeds Kiln's own sequences to a screen, past the program's parser.
fn inject(term: &mut Term<Listener>, sequence: &str) {
    Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new()
        .advance(term, sequence.as_bytes());
}

/// `row` and `col` count from 0.
fn move_to(term: &mut Term<Listener>, row: usize, col: usize) {
    inject(term, &format!("\x1b[{};{}H", row + 1, col + 1));
}

fn cursor(term: &Term<Listener>) -> (usize, usize) {
    let point = term.grid().cursor.point;
    (point.line.0.max(0) as usize, point.column.0)
}

/// Puts `term`'s cursor on `row`, moving the text with it: down by pulling lines from history
/// (blank ones once history is used up), up by scrolling lines into history.
fn align_cursor(term: &mut Term<Listener>, size: GridSize, row: usize, col: usize) {
    let (from, _) = cursor(term);
    if row > from {
        let down = row - from;
        let pulled = term.grid().history_size().min(down);
        if pulled > 0 {
            term.resize(GridSize {
                lines: size.lines + pulled,
                ..size
            });
            term.resize(size);
        }
        if down > pulled {
            inject(term, &format!("\x1b[{}T", down - pulled));
        }
    } else if row < from {
        inject(term, &format!("\x1b[{}S", from - row));
    }
    move_to(term, row, col);
}

impl TermModel {
    /// Feeds output with what the scanner found in it, swapping screens where the markers
    /// stand. `claude` says Claude Code is known to run here; `query` answers `OSC 7501;?`.
    ///
    /// At `self.left |= mem::take(&mut self.left_by_list);`: From the Claude the list had wrongly
    /// reported gone.
    pub(super) fn feed_scanned(
        &mut self,
        bytes: &[u8],
        found: &[(usize, Found)],
        claude: bool,
        now: Instant,
        mut query: impl FnMut(),
    ) {
        if claude {
            self.confirm_run();
        }
        let mut fed = 0;
        for &(end, what) in found {
            match what {
                Found::Signal(_) => continue,
                Found::Report => {
                    self.confirm_run();
                    continue;
                }
                Found::Query | Found::RunStart | Found::RunEnd | Found::Prompt => {}
            }
            self.feed_at(&bytes[fed..end], now);
            fed = end;
            match what {
                Found::Query => {
                    self.confirm_run();
                    query();
                }
                Found::RunStart => self.run_start(claude, now),
                Found::RunEnd => {
                    self.left |= mem::take(&mut self.left_by_list);
                    self.run_end();
                }
                Found::Prompt => self.prompt(),
                Found::Signal(_) | Found::Report => {}
            }
        }
        self.feed_at(&bytes[fed..], now);
    }

    /// At `if mode.contains(TermMode::ALT_SCREEN)`: A program inside tmux or an editor: the screen
    /// is not the shell's.
    ///
    /// At `if mode.contains(TermMode::BRACKETED_PASTE)`: Claude sets these just before the marker.
    fn run_start(&mut self, claude: bool, now: Instant) {
        if !matches!(self.run, RunState::Shell | RunState::Paused { .. }) {
            return;
        }
        self.left = false;
        self.left_by_list = false;
        self.flush_sync();
        let mode = *self.term.mode();
        if mode.contains(TermMode::ALT_SCREEN) {
            return;
        }
        let paused = match mem::take(&mut self.run) {
            RunState::Paused { run, lead } if claude => {
                let shell = self.bring_front(run);
                self.run = RunState::Run {
                    shell,
                    lead,
                    since: now,
                };
                return;
            }
            RunState::Paused { run, lead } => Some((run, lead)),
            _ => None,
        };
        let (row, col) = cursor(&self.term);
        let mut run = Box::new(new_term(self.size, self.scrollback, self.listener.clone()));
        move_to(&mut run, row, col);
        if mode.contains(TermMode::BRACKETED_PASTE) {
            inject(&mut run, "\x1b[?2004h");
        }
        if !mode.contains(TermMode::SHOW_CURSOR) {
            inject(&mut run, "\x1b[?25l");
        }
        let shell = self.bring_front(run);
        self.run = if claude {
            RunState::Run {
                shell,
                lead: row,
                since: now,
            }
        } else {
            RunState::Unconfirmed {
                shell,
                lead: row,
                since: now,
                output: Vec::new(),
                paused,
            }
        };
    }

    /// The end marker.
    fn run_end(&mut self) {
        match self.run {
            RunState::Unconfirmed { .. } => self.undo_run(),
            RunState::Run { .. } => self.leave_run(false),
            RunState::Shell | RunState::Paused { .. } => {}
        }
    }

    /// The shell shows a prompt: a run still in front was killed, a paused one is over.
    fn prompt(&mut self) {
        self.run_end();
        self.drop_paused();
    }

    /// At `let lead = match paused`: Claude back from a pause: what it wrote since belongs on its
    /// own screen.
    pub(super) fn confirm_run(&mut self) {
        match mem::take(&mut self.run) {
            RunState::Unconfirmed {
                shell,
                lead,
                since,
                output,
                paused,
            } => {
                let lead = match paused {
                    Some((run, kept)) => {
                        self.bring_front(run);
                        self.replay(&output);
                        kept
                    }
                    None => lead,
                };
                self.run = RunState::Run { shell, lead, since };
            }
            other => self.run = other,
        }
    }

    pub(super) fn watch(&self) -> Watch {
        match self.run {
            RunState::Unconfirmed { since, .. } => Watch::Unconfirmed(since + self.confirm_within),
            RunState::Run { since, .. } => Watch::Run(since),
            RunState::Shell | RunState::Paused { .. } => Watch::Nothing,
        }
    }

    /// The process list shows nothing running under the shell, though the run that started
    /// `since` is in front: it was killed with no end marker and no prompt report.
    pub(super) fn shell_idle(&mut self, started: Instant) {
        if matches!(self.run, RunState::Run { since, .. } if since == started) {
            self.leave_run(true);
            self.left_by_list = true;
            self.drop_paused();
        }
    }

    /// What the process list shows now and showed before.
    ///
    /// At `if !before && self.left_by_list`: Gone and back: Claude never left. A list that only
    /// still shows it after the end marker does not come here.
    ///
    /// At `if before && matches!(self.run, RunState::Run { …`: The list lags behind the start of a
    /// run: only Claude disappearing from it ends one.
    pub(super) fn claude_listed(&mut self, before: bool, seen: bool, now: Instant) {
        if seen {
            if !before && self.left_by_list {
                self.left = false;
            }
            self.confirm_run();
            return;
        }
        self.buffer_unconfirmed(&[], now);
        if before && matches!(self.run, RunState::Run { .. }) {
            self.leave_run(true);
            self.left_by_list = true;
        }
        self.drop_paused();
    }

    /// The agent typed into this terminal is gone.
    pub(super) fn agent_gone(&mut self) {
        // A `claude` typed by hand afterwards does not print in full.
        self.fold = None;
        match self.run {
            RunState::Unconfirmed { .. } => self.undo_run(),
            RunState::Run { .. } => {
                self.leave_run(true);
                self.drop_paused();
            }
            RunState::Shell | RunState::Paused { .. } => self.drop_paused(),
        }
    }

    /// The user typed or pasted: at the shell's screen, that ends a pause.
    pub(super) fn user_input(&mut self) {
        if !self.term.mode().contains(TermMode::ALT_SCREEN) {
            self.drop_paused();
        }
    }

    fn drop_paused(&mut self) {
        if matches!(self.run, RunState::Paused { .. }) {
            self.run = RunState::Shell;
        }
    }

    /// Brings the shell back and keeps the run's screen. With `prompt_drawn` the shell's
    /// prompt already stands on the run's screen, so that line is copied over.
    fn leave_run(&mut self, prompt_drawn: bool) {
        self.leave_run_on(prompt_drawn, cfg!(windows));
    }

    /// With `align` (Windows) the shell's cursor moves to where the run's was: ConPTY keeps a
    /// screen of its own and PowerShell draws at rows counted from there.
    fn leave_run_on(&mut self, prompt_drawn: bool, align: bool) {
        self.flush_sync();
        let (shell, lead) = match mem::take(&mut self.run) {
            RunState::Run { shell, lead, .. } => (shell, lead),
            other => {
                self.run = other;
                return;
            }
        };
        let (row, col) = cursor(&self.term);
        let line = self.term.grid()[Line(row as i32)].clone();
        let on_main = !self.term.mode().contains(TermMode::ALT_SCREEN);
        let run = self.bring_front(shell);
        inject(&mut self.term, "\x1b[0m\x1b[?2004l\x1b[?25h");
        if align && on_main {
            align_cursor(&mut self.term, self.size, row, col);
        }
        if prompt_drawn {
            let (at, _) = cursor(&self.term);
            let target = &mut self.term.grid_mut()[Line(at as i32)];
            for c in 0..self.size.cols {
                target[Column(c)] = line[Column(c)].clone();
            }
            move_to(&mut self.term, at, col);
        }
        self.run = RunState::Paused { run, lead };
        self.left = true;
    }

    /// Puts `next` in front and returns the screen that was there.
    fn bring_front(&mut self, mut next: Screen) -> Screen {
        next.selection = None;
        next.scroll_display(Scroll::Bottom);
        mem::swap(&mut self.term, &mut next);
        self.epoch += 1;
        next
    }

    /// Applies output held back by a synchronized update to the screen it was meant for.
    fn flush_sync(&mut self) {
        if self.parser.sync_bytes_count() > 0 {
            self.parser.stop_sync(&mut self.term);
        }
    }

    /// Keeps `bytes` while the run is unconfirmed; undoes the run once it waited too long or
    /// wrote too much.
    pub(super) fn buffer_unconfirmed(&mut self, bytes: &[u8], now: Instant) {
        let RunState::Unconfirmed { since, output, .. } = &mut self.run else {
            return;
        };
        if now.saturating_duration_since(*since) >= self.confirm_within
            || output.len() + bytes.len() > MAX_UNCONFIRMED
        {
            self.undo_run();
        } else {
            output.extend_from_slice(bytes);
        }
    }

    /// Gives an unconfirmed run's output to the shell's screen, as if there had been no marker.
    fn undo_run(&mut self) {
        let (shell, output, paused) = match mem::take(&mut self.run) {
            RunState::Unconfirmed {
                shell,
                output,
                paused,
                ..
            } => (shell, output, paused),
            other => {
                self.run = other;
                return;
            }
        };
        self.bring_front(shell);
        if let Some((run, lead)) = paused {
            self.run = RunState::Paused { run, lead };
        }
        self.replay(&output);
    }

    /// Feeds output already seen to the screen now in front.
    ///
    /// At `self.parser = Processor::new();`: The kept output starts between sequences; the parser
    /// that read it may not be there.
    fn replay(&mut self, output: &[u8]) {
        self.parser = Processor::new();
        self.listener.muted.store(true, Ordering::Relaxed);
        self.parser.advance(&mut self.term, output);
        self.listener.muted.store(false, Ordering::Relaxed);
    }

    /// Blank history rows that were above the run's first line.
    pub(super) fn blank_history(&self) -> usize {
        let lead = match self.run {
            RunState::Unconfirmed { lead, .. } | RunState::Run { lead, .. } => lead,
            RunState::Shell | RunState::Paused { .. } => 0,
        };
        let grid = self.term.grid();
        let history = grid.history_size();
        (0..lead.min(history))
            .take_while(|i| {
                let line = Line(*i as i32 - history as i32);
                (0..grid.columns()).all(|c| grid[line][Column(c)].c == ' ')
            })
            .count()
    }
}

#[cfg(test)]
#[path = "run_screen_tests.rs"]
mod tests;
