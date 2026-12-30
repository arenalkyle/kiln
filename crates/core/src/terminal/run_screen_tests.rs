#![allow(clippy::unwrap_used)]

use super::super::status::StatusScanner;
use super::*;

const START: &str = "\x1b[?2004h\x1b[?2031h\x1b[?1004h";
const CONFIRM: &str = "\x1b]7501;?\x1b\\";
const END: &str = "\x1b[?2031l\x1b[?1004l\x1b[?2004l\x1b]7501;state=clear\x1b\\";
const PROMPT: &str = "\x1b]9;9;C:\\x\x07";
const SIZE: GridSize = GridSize {
    cols: 40,
    lines: 10,
};

struct Fake {
    model: TermModel,
    scanner: StatusScanner,
    now: Instant,
    claude: bool,
}

impl Fake {
    fn new() -> Self {
        Self {
            model: TermModel::new(SIZE, 1000),
            scanner: StatusScanner::default(),
            now: Instant::now(),
            claude: false,
        }
    }

    fn feed(&mut self, text: &str) {
        let found = self.scanner.feed(text.as_bytes());
        self.model
            .feed_scanned(text.as_bytes(), &found, self.claude, self.now, || {});
    }

    fn lines(&mut self, what: &str, n: usize) {
        for i in 0..n {
            self.feed(&format!("{what} {i}\r\n"));
        }
    }

    fn has(&self, line: &str) -> bool {
        self.model.has_line_anywhere(line)
    }

    fn row(&self) -> usize {
        cursor(self.model.term()).0
    }

    /// A shell that printed `history` lines, then a confirmed run of `run` lines.
    fn running(history: usize, run: usize) -> Self {
        let mut f = Self::new();
        f.lines("shell", history);
        f.feed(START);
        f.feed(CONFIRM);
        f.lines("run", run);
        f
    }
}

/// At `assert_eq!(f.model.history_size(), 31);`: 40 lines from the last row: 31 above the screen,
/// none of them the blank lead.
#[test]
fn the_scrollback_holds_only_the_run_and_the_shell_comes_back() {
    let mut f = Fake::running(30, 0);
    assert_eq!(f.model.history_size(), 0, "nothing to scroll at the start");
    assert!(!f.has("shell 29"));
    f.lines("run", 40);
    assert!(f.has("run 0") && !f.has("shell 0"));
    assert_eq!(f.model.history_size(), 31);
    f.model.scroll_lines(1000);
    assert_eq!(f.model.visible_top_line(), "run 0");
    let epoch = f.model.screen_epoch();
    assert!(!f.model.claude_left());
    f.feed(END);
    assert!(f.model.claude_left(), "before the shell's prompt");
    f.feed(PROMPT);
    assert!(f.model.screen_epoch() > epoch);
    assert!(f.model.claude_left(), "the prompt does not undo it");
    assert!(f.has("shell 0") && f.has("shell 29") && !f.has("run 0"));
    assert!(!f.model.mode().contains(TermMode::BRACKETED_PASTE));
    assert!(f.model.mode().contains(TermMode::SHOW_CURSOR));
}

#[test]
fn split_markers_work_and_modes_carry_over() {
    let mut f = Fake::new();
    f.lines("shell", 3);
    for b in "\x1b[?25l\x1b[?2004h\x1b[?2031h".chars() {
        f.feed(&b.to_string());
    }
    assert_eq!(f.model.screen_epoch(), 1);
    assert_eq!(f.row(), 3);
    assert!(f.model.mode().contains(TermMode::BRACKETED_PASTE));
    assert!(!f.model.mode().contains(TermMode::SHOW_CURSOR));
    f.feed(CONFIRM);
    f.feed("hi");
    for b in END.chars() {
        f.feed(&b.to_string());
    }
    assert_eq!(f.model.screen_epoch(), 2);
    assert!(f.has("shell 2") && !f.has("hi"));
}

#[test]
fn a_resize_reaches_both_screens() {
    let mut f = Fake::running(30, 5);
    f.model.resize(GridSize { cols: 30, lines: 8 });
    f.lines("more", 3);
    f.feed(END);
    assert_eq!(f.model.term().grid().screen_lines(), 8);
    assert_eq!(f.model.term().grid().columns(), 30);
    assert!(f.has("shell 29"));
}

/// Ends a run whose cursor is on `row`, with and without row alignment.
fn end_on(history: usize, up_to: usize, align: bool) -> Fake {
    let mut f = Fake::new();
    f.lines("shell", history);
    f.feed(START);
    f.feed(CONFIRM);
    f.feed(&format!("\x1b[{};5H", up_to + 1));
    f.model.leave_run_on(false, align);
    f
}

/// At `let mut f = Fake::new();`: Lower down, all of it from history: the text moves down with the
/// cursor.
///
/// At `let f = end_on(3, 7, true);`: Lower down without history: blank rows come in at the top.
///
/// At `let mut f = Fake::new();`: A short history, less than needed.
///
/// At `let f = end_on(30, 2, true);`: Higher up: lines go into history.
#[test]
fn alignment_puts_the_shell_cursor_on_the_runs_row() {
    let mut f = Fake::new();
    f.lines("shell", 30);
    f.feed("\x1b[3;1H\x1b[J");
    let before = f.model.history_size();
    f.feed(START);
    f.feed(CONFIRM);
    f.feed("\x1b[9;5H");
    f.model.leave_run_on(false, true);
    assert_eq!(cursor(f.model.term()), (8, 4));
    assert_eq!(f.model.history_size(), before - 6);
    assert_eq!(f.model.line_text(7), "shell 22");

    let f = end_on(3, 7, true);
    assert_eq!(cursor(f.model.term()), (7, 4));
    assert_eq!(f.model.history_size(), 0);
    assert_eq!(f.model.line_text(0), "");
    assert_eq!(f.model.line_text(4), "shell 0");
    assert_eq!(f.model.line_text(6), "shell 2");

    let mut f = Fake::new();
    f.lines("shell", 11);
    f.feed("\x1b[H\x1b[2K\x1b[3;1H\x1b[J");
    let before = f.model.history_size();
    f.feed(START);
    f.feed(CONFIRM);
    f.feed("\x1b[9;1H");
    f.model.leave_run_on(false, true);
    assert_eq!(before, 2);
    assert_eq!(f.row(), 8);
    assert_eq!(f.model.history_size(), 0);
    assert_eq!(f.model.line_text(4), "shell 0");

    let f = end_on(30, 2, true);
    assert_eq!(f.row(), 2);
    assert_eq!(f.model.line_text(1), "shell 29");
    assert!(f.has("shell 0"));
}

#[test]
fn without_alignment_the_shell_cursor_stays() {
    let f = end_on(3, 7, false);
    assert_eq!(cursor(f.model.term()), (3, 0));
    assert_eq!(f.model.line_text(0), "shell 0");
}

/// At `for how in 0..3`: Ended, waited too long, wrote too much.
///
/// At `if how < 2`: The megabyte of case 2 pushes every earlier line out of the history.
#[test]
fn an_unconfirmed_run_is_replayed_into_the_shell() {
    for how in 0..3 {
        let mut f = Fake::new();
        f.lines("shell", 3);
        f.feed(START);
        f.lines("other", 20);
        assert!(!f.has("shell 0"));
        match how {
            0 => f.feed("\x1b[?2031l"),
            1 => {
                f.now += CONFIRM_WITHIN;
                f.feed("late\r\n");
                assert!(f.has("late"));
            }
            _ => f.feed(&"x".repeat(MAX_UNCONFIRMED)),
        }
        assert!(matches!(f.model.run, RunState::Shell), "case {how}");
        if how < 2 {
            assert!(f.has("other 19"), "case {how}");
            assert!(f.has("shell 0") && f.has("other 0"), "case {how}");
        }
    }
}

/// At `f.model.claude_listed(false, false, f.now);`: The list may not show Claude yet.
#[test]
fn the_process_list_confirms_a_run_and_ends_a_killed_one() {
    let mut f = Fake::new();
    f.lines("shell", 3);
    f.feed(START);
    f.model.claude_listed(false, false, f.now);
    f.model.claude_listed(false, true, f.now);
    f.now += CONFIRM_WITHIN;
    f.lines("run", 2);
    f.feed("PS> ");
    f.model.claude_listed(true, false, f.now);
    assert!(f.has("shell 2") && !f.has("run 0"));
    assert_eq!(f.model.line_text(f.row() as i32), "PS>");
    assert_eq!(cursor(f.model.term()).1, 4);
    assert!(matches!(f.model.run, RunState::Shell));
}

#[test]
fn a_killed_run_ends_at_the_prompt() {
    let mut f = Fake::running(3, 2);
    f.feed(PROMPT);
    f.feed("PS> ");
    assert!(f.has("shell 2") && !f.has("run 0"));
    assert!(matches!(f.model.run, RunState::Shell));
}

/// At `f.feed("\x1b[?1049h\x1b[?2031hedit");`: An editor on the alternate screen, and keys for it.
#[test]
fn a_paused_run_comes_back_with_its_screen() {
    let mut f = Fake::running(3, 20);
    f.feed(END);
    f.feed("\x1b[?1049h\x1b[?2031hedit");
    f.model.user_input();
    f.feed("\x1b[?2031l\x1b[?1049l");
    f.feed(START);
    f.feed("back\r\n");
    assert!(!f.has("run 0"), "not yet known to be Claude");
    f.feed(CONFIRM);
    assert!(f.has("back"));
    assert!(f.has("run 0") && !f.has("shell 0"));
}

#[test]
fn input_a_prompt_or_the_process_list_end_a_pause() {
    for how in 0..3 {
        let mut f = Fake::running(3, 20);
        f.feed(END);
        match how {
            0 => f.model.user_input(),
            1 => f.feed("\x1b]133;A\x1b\\"),
            _ => f.model.claude_listed(true, false, f.now),
        }
        f.feed(START);
        assert!(!f.has("run 0"), "case {how}");
    }
}

#[test]
fn the_alternate_screen_starts_no_run() {
    let mut f = Fake::new();
    f.feed("\x1b[?1049htmux\x1b[?2031h");
    f.feed(CONFIRM);
    assert_eq!(f.model.screen_epoch(), 0);
    assert!(f.has("tmux"));
}

#[test]
fn a_marker_inside_a_synchronized_update_keeps_its_order() {
    let mut f = Fake::new();
    f.feed("\x1b[?2026hbefore\x1b[?2031h\x1b[?2026l");
    f.feed(CONFIRM);
    assert!(!f.has("before"));
    f.feed(END);
    assert!(f.has("before"));
}

#[test]
fn a_listed_claude_resumes_its_screen_at_once() {
    let mut f = Fake::running(3, 20);
    f.feed(END);
    f.claude = true;
    f.feed(START);
    assert!(f.has("run 0"));
}

#[test]
fn another_program_does_not_take_a_paused_screen() {
    let mut f = Fake::running(3, 20);
    f.feed(END);
    f.feed(START);
    f.feed("fish\r\n");
    f.model.resize(GridSize { cols: 30, lines: 8 });
    f.feed("\x1b[?2031l");
    assert!(f.has("fish") && f.has("shell 0") && !f.has("run 0"));
    f.claude = true;
    f.feed(START);
    assert!(f.has("run 0"));
    assert_eq!(f.model.term().grid().columns(), 30);
}

#[test]
fn a_silent_unconfirmed_run_is_undone_on_time() {
    let mut f = Fake::new();
    f.lines("shell", 3);
    f.feed(START);
    let Watch::Unconfirmed(deadline) = f.model.watch() else {
        panic!("no deadline");
    };
    assert_eq!(deadline, f.now + CONFIRM_WITHIN);
    f.model.buffer_unconfirmed(&[], deadline);
    assert_eq!(f.model.watch(), Watch::Nothing);
    assert!(f.has("shell 0"));
}

#[test]
fn a_claude_killed_mid_update_leaves_its_last_line() {
    for how in 0..2 {
        let mut f = Fake::running(3, 2);
        f.feed("\x1b[?2026hPS> ");
        if how == 0 {
            f.model.claude_listed(true, false, f.now);
        } else {
            f.model.agent_gone();
        }
        assert_eq!(f.model.line_text(f.row() as i32), "PS>", "case {how}");
    }
}

#[test]
fn an_idle_shell_ends_the_run_it_was_read_for() {
    let mut f = Fake::running(3, 2);
    f.model.shell_idle(f.now + CONFIRM_WITHIN);
    assert!(f.has("run 0"), "another run");
    f.model.shell_idle(f.now);
    assert!(f.has("shell 0") && !f.has("run 0"));
}

/// At `f.feed(END);`: Its real end, while the list still shows it.
///
/// At `let mut f = Fake::running(3, 0);`: First listed only after the end marker: it is on its way
/// out.
#[test]
fn a_claude_wrongly_listed_gone_counts_again() {
    let now = Instant::now();
    let mut f = Fake::running(3, 0);
    f.model.claude_listed(false, true, now);
    f.model.claude_listed(true, false, now);
    assert!(f.model.claude_left());
    f.model.claude_listed(false, true, now);
    assert!(!f.model.claude_left());
    f.feed(END);
    f.model.claude_listed(true, true, now);
    assert!(f.model.claude_left());

    let mut f = Fake::running(3, 0);
    f.feed(END);
    f.model.claude_listed(false, true, now);
    assert!(f.model.claude_left());
}

#[test]
fn copy_is_exact_on_both_sides_of_a_run() {
    use super::super::select::{SelectAt, SelectBy};
    fn pick(model: &mut TermModel, row: i32) {
        let at = |col, right_half| SelectAt {
            row,
            col,
            right_half,
        };
        model.start_selection(at(0, false), SelectBy::Character);
        model.extend_selection(at(6, true));
    }
    let mut f = Fake::new();
    f.feed("shell é漢\r\n");
    pick(&mut f.model, 0);
    assert_eq!(f.model.selection_text().as_deref(), Some("shell é"));
    f.feed(START);
    f.feed(CONFIRM);
    assert_eq!(f.model.selection_text().as_deref(), Some("shell é"));
    assert!(f.model.held());
    f.feed("\x1b[H\x1b[2Jrun 👍x");
    pick(&mut f.model, 0);
    assert_eq!(f.model.selection_text().as_deref(), Some("run 👍x"));
    f.feed(END);
    f.feed(PROMPT);
    assert_eq!(f.model.selection_text().as_deref(), Some("run 👍x"));
    assert!(f.model.held());
    let top = f.model.history_size();
    f.model.scroll_lines(i32::try_from(top).unwrap());
    let row = (0..i32::try_from(SIZE.lines).unwrap()).find(|&r| {
        pick(&mut f.model, r);
        f.model.selection_text().as_deref() == Some("shell é")
    });
    assert!(row.is_some());
}
