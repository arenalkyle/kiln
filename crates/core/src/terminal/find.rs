//! Find in a terminal: plain text over the screen in front and its scrollback, wrapped lines
//! included. [`Finder`] keeps the matches and the current one; [`Needle`] also marks what is on
//! screen, for painting.

use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Flags, Hyperlink};
use alacritty_terminal::term::search::RegexSearch;

use super::model::TermModel;

/// The newest matches kept; with more the count reads "1,000+".
pub const MAX_MATCHES: usize = 1000;

/// Lines searched at a time, from the bottom up, so that the cap ends the search early.
const CHUNK: i32 = 256;

/// The longest wrapped line followed out of the viewport when marking it.
const MAX_WRAPPED: i32 = 100;

/// The current match is marked on its first cell, which moves with it through new output,
/// history that falls off and reflow. The mark is a hyperlink ID: nothing draws it.
const MARK: &str = "kiln-find:";

static MARKS: AtomicU64 = AtomicU64::new(1);

/// The first and last cell, both included.
type Span = (Point, Point);

/// The text looked for. Capitals count only when it has one.
pub struct Needle(Option<RegexSearch>);

/// One row's part of a match, in viewport cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mark {
    pub row: i32,
    pub col: usize,
    pub cells: usize,
    pub current: bool,
}

impl Needle {
    /// At `Self`: Text too long to compile matches nothing.
    pub fn new(text: &str) -> Self {
        let escaped: String = text
            .chars()
            .flat_map(|c| {
                let meta = r"\.+*?()|[]{}^$#&-~".contains(c);
                meta.then_some('\\').into_iter().chain([c])
            })
            .collect();
        Self(
            (!text.is_empty())
                .then(|| RegexSearch::new(&escaped).ok())
                .flatten(),
        )
    }

    /// The matches from `first` to `last` (whole logical lines), oldest first.
    fn between(&mut self, model: &TermModel, first: Line, last: Line) -> Vec<Span> {
        let mut found = Vec::new();
        let Some(regex) = self.0.as_mut() else {
            return found;
        };
        let term = model.term();
        let grid = term.grid();
        let end = Point::new(last, term.last_column());
        let mut from = Point::new(first, Column(0));
        while let Some(m) = term.regex_search_right(regex, from, end) {
            let (start, mut stop) = (*m.start(), *m.end());
            if start < from || stop > end {
                break;
            }
            if grid[stop].flags.contains(Flags::WIDE_CHAR) && stop.column < term.last_column() {
                stop.column += 1;
            }
            found.push((start, stop));
            if stop >= end {
                break;
            }
            from = if stop.column < term.last_column() {
                Point::new(stop.line, stop.column + 1)
            } else {
                Point::new(stop.line + 1, Column(0))
            };
        }
        found
    }

    /// What to tint in the viewport. `mark` is [`Finder::mark`].
    ///
    /// At `let (mut first, mut last) = ((-offset - …`: One line above the viewport too: it peeks in
    /// during a sub-line scroll.
    pub fn visible(&mut self, model: &TermModel, mark: u64) -> Vec<Mark> {
        let lines = model.size().lines as i32;
        let offset = model.display_offset() as i32;
        self.tinted(model, -1..lines, offset, mark)
    }

    /// What to tint on the terminal lines `lines`, each mark numbered by its line.
    pub fn lines(&mut self, model: &TermModel, lines: Range<i32>, mark: u64) -> Vec<Mark> {
        self.tinted(model, lines, 0, mark)
    }

    /// What to tint in the rows `live` of the live screen, wherever the view is scrolled to,
    /// numbered from 0 as the first of them.
    pub fn live(&mut self, model: &TermModel, live: Range<usize>, mark: u64) -> Vec<Mark> {
        self.tinted(model, 0..live.len() as i32, -(live.start as i32), mark)
    }

    /// The matches on the rows `shown` of a view scrolled `offset` lines up.
    fn tinted(
        &mut self,
        model: &TermModel,
        shown: Range<i32>,
        offset: i32,
        mark: u64,
    ) -> Vec<Mark> {
        let top = -(model.history_size() as i32);
        let bottom = model.size().lines as i32 - 1;
        let (mut first, mut last) = (
            (shown.start - offset).max(top),
            (shown.end - 1 - offset).min(bottom),
        );
        let low = (first - MAX_WRAPPED).max(top);
        while first > low && wraps(model, first - 1) {
            first -= 1;
        }
        let high = (last + MAX_WRAPPED).min(bottom);
        while last < high && wraps(model, last) {
            last += 1;
        }
        let id = format!("{MARK}{mark}");
        let cols = model.size().cols;
        let mut marks = Vec::new();
        for (start, end) in self.between(model, Line(first), Line(last)) {
            let current = marked(model, start, &id);
            for line in start.line.0..=end.line.0 {
                let row = line + offset;
                if !shown.contains(&row) {
                    continue;
                }
                let from = if line == start.line.0 {
                    start.column.0
                } else {
                    0
                };
                let to = if line == end.line.0 {
                    end.column.0 + 1
                } else {
                    cols
                };
                marks.push(Mark {
                    row,
                    col: from,
                    cells: to - from,
                    current,
                });
            }
        }
        marks
    }
}

fn wraps(model: &TermModel, line: i32) -> bool {
    let term = model.term();
    term.grid()[Point::new(Line(line), term.last_column())]
        .flags
        .contains(Flags::WRAPLINE)
}

fn marked(model: &TermModel, at: Point, id: &str) -> bool {
    model.term().grid()[at]
        .hyperlink()
        .is_some_and(|h| h.id() == id)
}

/// What the bar shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// Counted from the oldest match kept, from 1; 0 without matches.
    pub current: usize,
    pub total: usize,
    /// There are more than [`MAX_MATCHES`].
    pub capped: bool,
    /// A full-screen program keeps its own history: only its screen is searched.
    pub screen_only: bool,
}

pub struct Finder {
    needle: Needle,
    /// Oldest first.
    matches: Vec<Span>,
    current: usize,
    capped: bool,
    screen_only: bool,
    mark: u64,
    /// The screen the matches are on.
    epoch: u64,
}

impl Finder {
    pub fn new(text: &str) -> Self {
        Self {
            needle: Needle::new(text),
            matches: Vec::new(),
            current: 0,
            capped: false,
            screen_only: false,
            mark: MARKS.fetch_add(1, Ordering::Relaxed),
            epoch: 0,
        }
    }

    pub fn mark(&self) -> u64 {
        self.mark
    }

    pub fn counts(&self) -> Counts {
        Counts {
            current: if self.matches.is_empty() {
                0
            } else {
                self.current + 1
            },
            total: self.matches.len(),
            capped: self.capped,
            screen_only: self.screen_only,
        }
    }

    /// Searches again, keeping the current match: the marked one, else the last at or before
    /// where it was, else the oldest. The first search, and one after another screen came to the
    /// front, starts at the newest.
    pub fn search(&mut self, model: &mut TermModel) {
        let was = (self.epoch == model.screen_epoch())
            .then(|| self.matches.get(self.current).copied())
            .flatten();
        self.epoch = model.screen_epoch();
        self.screen_only = model.mode().contains(TermMode::ALT_SCREEN);
        let top = if self.screen_only {
            0
        } else {
            -(model.history_size() as i32)
        };
        let mut chunks = Vec::new();
        let mut count = 0;
        let mut last = model.size().lines as i32 - 1;
        while last >= top && count <= MAX_MATCHES {
            let mut first = (last - CHUNK + 1).max(top);
            while first > top && wraps(model, first - 1) {
                first -= 1;
            }
            let chunk = self.needle.between(model, Line(first), Line(last));
            count += chunk.len();
            chunks.push(chunk);
            last = first - 1;
        }
        self.capped = count > MAX_MATCHES;
        self.matches = chunks.into_iter().rev().flatten().collect();
        self.matches
            .drain(..self.matches.len().saturating_sub(MAX_MATCHES));

        self.current = self.matches.len().saturating_sub(1);
        if let Some((old, _)) = was {
            let id = format!("{MARK}{}", self.mark);
            self.current = self
                .matches
                .iter()
                .rposition(|(start, _)| marked(model, *start, &id))
                .or_else(|| self.matches.iter().rposition(|(start, _)| *start <= old))
                .unwrap_or(0);
        }
        self.remark(model);
    }

    /// One match older (up) or newer (down), round at the ends.
    pub fn step(&mut self, model: &mut TermModel, older: bool) {
        self.search(model);
        let n = self.matches.len();
        if n > 0 {
            self.current = (self.current + if older { n - 1 } else { 1 }) % n;
            self.remark(model);
        }
    }

    /// Moves the mark to the current match. A new ID leaves older marks meaningless.
    ///
    /// At `let id = format!("{MARK}{}", self.mark);`: It takes the place of a link the program
    /// made: Kiln reads none.
    fn remark(&mut self, model: &mut TermModel) {
        let Some(&(start, _)) = self.matches.get(self.current) else {
            return;
        };
        self.mark = MARKS.fetch_add(1, Ordering::Relaxed);
        let cell = &mut model.term_mut().grid_mut()[start];
        let id = format!("{MARK}{}", self.mark);
        cell.set_hyperlink(Some(Hyperlink::new(Some(id), String::new())));
    }

    /// The line the current match starts on, and whether it ends right of the middle.
    pub fn current_at(&self, model: &TermModel) -> Option<(i32, bool)> {
        let (start, end) = self.matches.get(self.current)?;
        Some((start.line.0, end.column.0 >= model.size().cols / 2))
    }

    /// Scrolls to the current match if it is out of sight, or under the bar: the first
    /// `covered` rows from the middle column on, or behind the live rows `pinned` over the
    /// bottom of a scrolled view. True if the view moved.
    pub fn reveal(
        &self,
        model: &mut TermModel,
        covered: usize,
        pinned: Option<Range<usize>>,
    ) -> bool {
        let Some(&(start, end)) = self.matches.get(self.current) else {
            return false;
        };
        let size = model.size();
        let offset = model.display_offset() as i32;
        let row = start.line.0 + offset;
        let under = row < covered as i32 && end.column.0 >= size.cols / 2;
        let mut end_row = size.lines as i32;
        // The rows of the box that will lie over the view once it is scrolled.
        let boxed = pinned.as_ref().map_or(0, |p| p.len());
        if let Some(p) = pinned.filter(|_| offset > 0) {
            if usize::try_from(start.line.0).is_ok_and(|l| p.contains(&l)) {
                return false;
            }
            end_row = (end_row - p.len() as i32).min(p.start as i32 + offset);
        }
        if (0..end_row).contains(&row) && !under {
            return false;
        }
        let history = model.history_size() as i32;
        let middle = size.lines.saturating_sub(boxed) as i32 / 2;
        let target = (middle - start.line.0).clamp(0, history);
        model.scroll_lines(target - offset);
        target != offset
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::terminal::model::GridSize;

    fn model(cols: usize, lines: usize, history: usize, text: &str) -> TermModel {
        let mut m = TermModel::new(GridSize { cols, lines }, history);
        m.feed(text.as_bytes());
        m
    }

    fn rows(n: std::ops::Range<usize>) -> String {
        n.map(|i| format!("row {i}\r\n")).collect()
    }

    fn find(m: &mut TermModel, text: &str) -> Finder {
        let mut f = Finder::new(text);
        f.search(m);
        f
    }

    fn at(f: &Finder) -> (usize, usize) {
        (f.counts().current, f.counts().total)
    }

    /// The text of the line the current match starts on.
    fn line(f: &Finder, m: &TermModel) -> String {
        m.line_text(f.matches[f.current].0.line.0)
    }

    #[test]
    fn starts_at_the_newest_and_goes_round() {
        let mut m = model(40, 5, 100, &rows(0..20));
        let mut f = find(&mut m, "row 1");
        assert_eq!(at(&f), (11, 11));
        f.step(&mut m, true);
        assert_eq!(at(&f), (10, 11));
        f.step(&mut m, false);
        f.step(&mut m, false);
        assert_eq!(at(&f), (1, 11));
        assert_eq!(line(&f, &m), "row 1");
        f.step(&mut m, true);
        assert_eq!(at(&f), (11, 11));
    }

    /// At `assert_eq!(at(&find(&mut m, "opklm")), (0, 0));`: Not across a real line break.
    #[test]
    fn a_wrapped_line_is_one_line() {
        let mut m = model(10, 5, 100, "abcdefghijklmnop\r\nklm\r\n");
        let f = find(&mut m, "ijklm");
        assert_eq!(at(&f), (1, 1));
        let mut needle = Needle::new("ijklm");
        let marks = needle.visible(&m, f.mark());
        let cells: Vec<_> = marks.iter().map(|k| (k.row, k.col, k.cells)).collect();
        assert_eq!(cells, [(0, 8, 2), (1, 0, 3)]);
        assert!(marks.iter().all(|k| k.current));
        assert_eq!(at(&find(&mut m, "opklm")), (0, 0));
    }

    /// At `let mut m = model(4, 3, 10, "ab漢");`: A wide character in the last two columns ends the
    /// search.
    #[test]
    fn wide_characters_take_two_cells() {
        let mut m = model(20, 3, 10, "a漢字b 漢");
        let f = find(&mut m, "漢字");
        assert_eq!(at(&f), (1, 1));
        let marks = Needle::new("漢字").visible(&m, f.mark());
        assert_eq!((marks[0].col, marks[0].cells), (1, 4));
        assert_eq!(at(&find(&mut m, "漢")), (2, 2));
        assert_eq!(at(&find(&mut m, "字b")), (1, 1));
        let mut m = model(4, 3, 10, "ab漢");
        assert_eq!(at(&find(&mut m, "漢")), (1, 1));
    }

    #[test]
    fn regex_characters_are_plain_text() {
        let mut m = model(60, 3, 10, r"a.b axb (x)* [y] c:\d $^ e|f");
        for text in ["a.b", "(x)*", "[y]", r"c:\d", "$^", "e|f"] {
            assert_eq!(at(&find(&mut m, text)), (1, 1), "{text}");
        }
    }

    #[test]
    fn capitals_count_only_when_the_text_has_one() {
        let mut m = model(40, 3, 10, "Error error ERROR");
        assert_eq!(find(&mut m, "error").counts().total, 3);
        assert_eq!(find(&mut m, "Error").counts().total, 1);
        assert_eq!(find(&mut m, "").counts(), Counts::default());
    }

    #[test]
    fn output_keeps_the_current_match() {
        let mut m = model(40, 5, 1000, &rows(0..5));
        m.feed(b"same\r\nsame 2\r\nsame\r\n");
        let mut f = find(&mut m, "same");
        f.step(&mut m, true);
        assert_eq!(line(&f, &m), "same 2");
        m.feed(rows(5..50).as_bytes());
        m.feed(b"same\r\n");
        f.search(&mut m);
        assert_eq!(at(&f), (2, 4));
        assert_eq!(line(&f, &m), "same 2");
    }

    #[test]
    fn a_match_on_a_link_is_marked_too() {
        let mut m = model(
            40,
            5,
            1000,
            "\x1b]8;;https://a.test\x07same\x1b]8;;\x07\r\nsame\r\n",
        );
        let mut f = find(&mut m, "same");
        f.step(&mut m, true);
        m.feed(rows(0..30).as_bytes());
        m.feed(b"same\r\n");
        f.search(&mut m);
        assert_eq!(at(&f), (1, 3));
        let marks = Needle::new("same").visible(&m, f.mark());
        assert!(marks.iter().all(|k| !k.current), "it is out of sight");
        f.reveal(&mut m, 0, None);
        let marks = Needle::new("same").visible(&m, f.mark());
        assert!(marks.iter().any(|k| k.current));
    }

    /// At `m.feed(rows(30..72).as_bytes());`: The history is full: every line moves up, and the
    /// oldest go.
    ///
    /// At `m.feed(rows(72..92).as_bytes());`: The current one goes too: the oldest left is nearest
    /// to where it was.
    #[test]
    fn history_that_falls_off_the_end() {
        let mut m = model(40, 5, 50, &rows(0..20));
        m.feed(b"mark a\r\n");
        m.feed(rows(20..30).as_bytes());
        m.feed(b"mark b\r\nmark c\r\n");
        let mut f = find(&mut m, "mark");
        f.step(&mut m, true);
        assert_eq!(line(&f, &m), "mark b");
        m.feed(rows(30..72).as_bytes());
        f.search(&mut m);
        assert_eq!(line(&f, &m), "mark b");
        assert_eq!(at(&f), (1, 2));
        m.feed(rows(72..92).as_bytes());
        m.feed(b"mark d\r\n");
        f.search(&mut m);
        assert_eq!(at(&f), (1, 1));
        assert_eq!(line(&f, &m), "mark d");
    }

    #[test]
    fn at_most_a_thousand_of_the_newest() {
        let mut m = model(40, 5, 5000, &rows(0..1500));
        let f = find(&mut m, "row");
        assert_eq!(at(&f), (1000, 1000));
        assert!(f.counts().capped);
        assert_eq!(m.line_text(f.matches[0].0.line.0), "row 500");
        let mut m = model(40, 5, 5000, &rows(0..1000));
        assert!(!find(&mut m, "row").counts().capped);
    }

    #[test]
    fn scrolls_only_to_a_match_out_of_sight() {
        let mut m = model(40, 10, 1000, &format!("needle\r\n{}", rows(0..100)));
        m.feed(b"needle");
        let mut f = find(&mut m, "needle");
        assert!(!f.reveal(&mut m, 2, None));
        assert_eq!(m.display_offset(), 0);
        f.step(&mut m, true);
        assert!(f.reveal(&mut m, 2, None));
        assert!(m.screen_has_line("needle"));
        let offset = m.display_offset();
        assert!(!f.reveal(&mut m, 2, None));
        assert_eq!(m.display_offset(), offset);
    }

    #[test]
    fn a_match_behind_the_pinned_rows_is_scrolled_to() {
        let text = format!("{}needle low\r\n{}", rows(0..30), rows(30..38));
        let mut m = model(40, 10, 1000, &text);
        let f = find(&mut m, "needle");
        m.scroll_lines(2);
        assert!(!f.reveal(&mut m, 0, None), "row 2 of 10");
        assert!(!f.reveal(&mut m, 0, Some(6..10)), "above the box");
        m.scroll_lines(5);
        assert!(!f.reveal(&mut m, 0, None), "row 7 of 10");
        assert!(f.reveal(&mut m, 0, Some(6..10)), "behind the box");
        assert_eq!(
            m.display_offset(),
            3,
            "to the middle of what the box leaves"
        );
    }

    #[test]
    fn a_match_is_centred_above_a_box_of_half_the_pane() {
        let text = format!("{}needle high\r\n{}", rows(0..30), rows(30..60));
        let mut m = model(40, 10, 1000, &text);
        let f = find(&mut m, "needle");
        m.scroll_to_bottom();
        assert!(f.reveal(&mut m, 0, Some(5..10)));
        let row = f.matches[f.current].0.line.0 + m.display_offset() as i32;
        assert_eq!(row, 2, "above the box");
    }

    #[test]
    fn matches_in_the_pinned_rows_are_tinted_there() {
        let mut m = model(40, 5, 100, &format!("{}needle", rows(0..20)));
        let f = find(&mut m, "needle");
        m.scroll_lines(12);
        let mut needle = Needle::new("needle");
        assert!(needle.visible(&m, f.mark()).is_empty());
        let marks = needle.live(&m, 3..5, f.mark());
        let cells: Vec<_> = marks.iter().map(|k| (k.row, k.col, k.cells)).collect();
        assert_eq!(cells, [(1, 0, 6)]);
        assert!(marks[0].current);
    }

    #[test]
    fn a_full_screen_program_has_only_its_screen() {
        let mut m = model(40, 5, 100, &rows(0..20));
        m.feed(b"\x1b[?1049h\x1b[Hrow here");
        let f = find(&mut m, "row");
        assert!(f.counts().screen_only);
        assert_eq!(at(&f), (1, 1));
        m.feed(b"\x1b[?1049l");
        let f = find(&mut m, "row");
        assert!(!f.counts().screen_only);
        assert_eq!(f.counts().total, 20);
    }

    /// At `let limit = if cfg!(debug_assertions) { 2000 } …`: The spec's 100 ms is for a release
    /// build.
    #[test]
    fn a_word_ten_thousand_lines_up_is_found_quickly() {
        let text: String = (0..10_100)
            .map(|i| format!("{i:>6} {}\r\n", "lorem ipsum dolor sit amet ".repeat(3)))
            .collect();
        let mut m = model(100, 30, 20_000, &format!("aardvark\r\n{text}"));
        let start = Instant::now();
        let f = find(&mut m, "aardvark");
        let took = start.elapsed();
        eprintln!("10,000 lines searched in {took:?}");
        assert_eq!(at(&f), (1, 1));
        let limit = if cfg!(debug_assertions) { 2000 } else { 100 };
        assert!(took < Duration::from_millis(limit), "{took:?}");
    }
}
