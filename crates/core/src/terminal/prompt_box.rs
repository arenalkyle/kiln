//! Where Claude Code's prompt is on the live screen, so that a view scrolled up can keep
//! showing it. Read from the screen alone: the text cursor stands in a box between two rules
//! that span the screen, whose first row starts with a prompt mark; the footer and any menu
//! are under it. A hidden cursor counts when Claude draws its own, as an inverse cell in the box.

use std::ops::Range;

use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::Flags;

use super::TermModel;

/// What the first row of the prompt starts with: a prompt, a shell command, a memory note.
const MARKS: [char; 4] = ['❯', '!', '#', '>'];
const RULE: char = '─';

/// The box's two rules and the text rows between them.
struct Found {
    top: i32,
    bottom: i32,
}

fn rows(model: &TermModel) -> i32 {
    i32::try_from(model.size().lines).unwrap_or(i32::MAX)
}

fn is_rule(model: &TermModel, line: i32) -> bool {
    let text = model.line_text(line);
    text.starts_with(RULE)
        && text.ends_with(RULE)
        && text.chars().count() * 10 >= model.size().cols * 9
}

fn starts_prompt(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| MARKS.contains(&c)) && chars.next().is_none_or(char::is_whitespace)
}

fn find(model: &TermModel) -> Option<Found> {
    let cursor = model.term().grid().cursor.point.line.0;
    if cursor < 0 || cursor >= rows(model) || is_rule(model, cursor) {
        return None;
    }
    let top = (0..cursor).rev().find(|l| is_rule(model, *l))?;
    let bottom = (cursor + 1..rows(model)).find(|l| is_rule(model, *l))?;
    let continues = |l: i32| {
        let text = model.line_text(l);
        text.is_empty() || text.starts_with("  ")
    };
    let has_cursor = model.mode().contains(TermMode::SHOW_CURSOR)
        || (top + 1..bottom).any(|l| has_inverse(model, l));
    (has_cursor && starts_prompt(&model.line_text(top + 1)) && (top + 2..bottom).all(continues))
        .then_some(Found { top, bottom })
}

fn has_inverse(model: &TermModel, line: i32) -> bool {
    let row = &model.term().grid()[Line(line)];
    (0..model.size().cols).any(|c| row[Column(c)].flags.contains(Flags::INVERSE))
}

/// The live rows from the box's upper rule to the last one with anything under it. `None` when
/// unsure: no cursor, or no box around it.
pub fn prompt_box(model: &TermModel) -> Option<Range<Line>> {
    let found = find(model)?;
    Some(Line(found.top)..Line(used_end(model, found.bottom)))
}

/// The row after the last one with text from `from` down, at least the one after `from`.
fn used_end(model: &TermModel, from: i32) -> i32 {
    let last = (from..rows(model))
        .rev()
        .find(|l| !model.line_text(*l).is_empty())
        .unwrap_or(from);
    last + 1
}

/// The live rows of Claude's prompt area, which belong on the pane's bottom edge with the
/// screen's empty rows above them: the prompt box and what is under it or, while Claude asks, what
/// starts at the last rule that is on the first row or under an empty one. `None` when no start is
/// found, so that the screen is drawn as it is.
pub fn prompt_area(model: &TermModel) -> Option<Range<usize>> {
    let area = match prompt_box(model) {
        Some(area) => area.start.0..area.end.0,
        None if asks(model) => {
            let start = (0..rows(model))
                .rev()
                .find(|&l| is_rule(model, l) && (l == 0 || model.line_text(l - 1).is_empty()))?;
            start..used_end(model, start)
        }
        None => return None,
    };
    Some(usize::try_from(area.start).ok()?..usize::try_from(area.end).ok()?)
}

/// The part of `area` that is drawn over a pane of `screen` rows: at most half of it, and
/// always with the cursor's row. `None` when there is no room for one.
pub fn pinned_rows(area: Range<Line>, cursor: Line, screen: usize) -> Option<Range<usize>> {
    let start = usize::try_from(area.start.0).ok()?;
    let end = usize::try_from(area.end.0).ok()?;
    let cursor = usize::try_from(cursor.0).ok()?;
    let most = screen / 2;
    if most == 0 || end <= start {
        return None;
    }
    let from = end.saturating_sub(most).min(cursor).max(start);
    Some(from..end.min(from + most))
}

/// The live rows to draw over a scrolled view, if the prompt is found.
pub fn pinned(model: &TermModel) -> Option<Range<usize>> {
    let area = prompt_box(model)?;
    let cursor = model.term().grid().cursor.point.line;
    pinned_rows(area, cursor, model.size().lines)
}

/// Whether the box holds nothing the user typed: nothing after the mark but the dim text of a
/// suggestion.
pub fn prompt_is_empty(model: &TermModel) -> bool {
    let Some(found) = find(model) else {
        return false;
    };
    let grid = model.term().grid();
    found.bottom == found.top + 2
        && (1..model.size().cols).all(|c| {
            let cell = &grid[Point::new(Line(found.top + 1), Column(c))];
            cell.c.is_whitespace() || cell.flags.contains(Flags::DIM)
        })
}

/// Whether the character before the cursor is a backslash, which makes Enter a new line.
pub fn enter_adds_a_line(model: &TermModel) -> bool {
    let at = model.term().grid().cursor.point;
    at.column.0 > 0 && model.term().grid()[Point::new(at.line, at.column - 1)].c == '\\'
}

/// Whether Claude waits on a permission prompt, a question or another choice: the cursor is
/// hidden and the screen ends in the line that offers to cancel.
pub fn asks(model: &TermModel) -> bool {
    if model.mode().contains(TermMode::SHOW_CURSOR) {
        return false;
    }
    let mut last: Vec<String> = (0..rows(model))
        .rev()
        .map(|l| model.line_text(l))
        .filter(|t| !t.is_empty())
        .take(2)
        .collect();
    last.reverse();
    let joined = last
        .iter()
        .map(|t| t.trim())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    joined.contains("esc to cancel")
}

/// Where the text starts on every row of the box, after the mark or the indent.
const TEXT_COL: usize = 2;
const MOST_KEYS: usize = 2000;
/// What Claude Code shows for a paste, which the arrows pass as one character.
const PLACEHOLDERS: [&str; 3] = ["[Pasted text #", "[Image #", "[...Truncated text #"];

/// The column after the last typed character of a row. Dim text is a suggestion, not input.
fn text_end(model: &TermModel, line: i32) -> usize {
    let row = &model.term().grid()[Line(line)];
    (TEXT_COL..model.size().cols)
        .rev()
        .find_map(|c| {
            let cell = &row[Column(c)];
            let typed = !cell.c.is_whitespace()
                && !cell.flags.intersects(Flags::DIM | Flags::WIDE_CHAR_SPACER);
            let width = if cell.flags.contains(Flags::WIDE_CHAR) {
                2
            } else {
                1
            };
            typed.then_some(c + width)
        })
        .unwrap_or(0)
}

/// The characters of a row before `col`: the right arrows from the start of the row to there.
fn chars_before(model: &TermModel, line: i32, col: usize) -> usize {
    let row = &model.term().grid()[Line(line)];
    (TEXT_COL..col)
        .filter(|c| !row[Column(*c)].flags.contains(Flags::WIDE_CHAR_SPACER))
        .count()
}

/// Whether every character of the row is one cell (or one wide cell) and one arrow step: not
/// so for joined or combined characters, flags and skin tones.
fn countable(model: &TermModel, line: i32) -> bool {
    let row = &model.term().grid()[Line(line)];
    (0..model.size().cols).all(|c| {
        let cell = &row[Column(c)];
        cell.zerowidth().is_none_or(<[char]>::is_empty)
            && !matches!(cell.c, '\u{1F1E6}'..='\u{1F1FF}' | '\u{1F3FB}'..='\u{1F3FF}')
    })
}

/// Whether a paste placeholder, which may be wrapped, has a part on one of `lines`.
fn has_placeholder(model: &TermModel, found: &Found, lines: [i32; 2]) -> bool {
    let mut text = String::new();
    let mut starts = Vec::new();
    for line in found.top + 1..found.bottom {
        starts.push((text.len(), line));
        text.extend(model.line_text(line).chars().skip(TEXT_COL));
        text.push(' ');
    }
    let line_at = |at: usize| {
        let after = starts.partition_point(|(start, _)| *start <= at);
        starts[after.saturating_sub(1)].1
    };
    PLACEHOLDERS.iter().any(|mark| {
        text.match_indices(mark).any(|(from, _)| {
            let to = text[from..].find(']').map_or(text.len() - 1, |i| from + i);
            lines
                .iter()
                .any(|l| (line_at(from)..=line_at(to)).contains(l))
        })
    })
}

/// Whether the word before the cursor names a file, so that a menu may be open that takes the
/// up and down arrows.
fn file_menu(model: &TermModel) -> bool {
    let at = model.term().grid().cursor.point;
    let before: String = model
        .line_text(at.line.0)
        .chars()
        .chain(std::iter::repeat(' '))
        .take(at.column.0)
        .collect();
    before
        .rsplit(char::is_whitespace)
        .next()
        .is_some_and(|word| word.starts_with('@'))
}

/// The arrow keys that take Claude's text cursor to the character at `col` of the live row
/// `line`: left to the start of the cursor's row, up or down, then right. Every left and right
/// stays in one row, so wrapped and real line ends need no telling apart. `None` when there is
/// no typed character there, or where the arrows would not land on it.
pub fn cursor_keys(model: &TermModel, line: i32, col: usize) -> Option<Vec<u8>> {
    let found = find(model)?;
    let text = found.top + 1..found.bottom;
    let cursor = model.term().grid().cursor.point;
    let (from, at) = (cursor.line.0, cursor.column.0);
    if !text.contains(&line) || col < TEXT_COL || col >= text_end(model, line) || at < TEXT_COL {
        return None;
    }
    let spacer = model.term().grid()[Point::new(Line(line), Column(col))]
        .flags
        .contains(Flags::WIDE_CHAR_SPACER);
    let col = col - usize::from(spacer);
    if !countable(model, from)
        || !countable(model, line)
        || has_placeholder(model, &found, [from, line])
        || (line != from && file_menu(model))
    {
        return None;
    }
    let here = chars_before(model, from, at);
    let there = chars_before(model, line, col);
    let (left, up, down, right) = if line == from {
        (here.saturating_sub(there), 0, 0, there.saturating_sub(here))
    } else {
        let rows = usize::try_from(line.abs_diff(from)).ok()?;
        let up = if line < from { rows } else { 0 };
        (here, up, rows - up, there)
    };
    if left + up + down + right > MOST_KEYS {
        return None;
    }
    let lead = if model.mode().contains(TermMode::APP_CURSOR) {
        "\x1bO"
    } else {
        "\x1b["
    };
    let keys: String = [('D', left), ('A', up), ('B', down), ('C', right)]
        .into_iter()
        .map(|(code, n)| format!("{lead}{code}").repeat(n))
        .collect();
    Some(keys.into_bytes())
}

#[cfg(test)]
#[path = "prompt_box/tests.rs"]
mod tests;
