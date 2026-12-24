//! Where Claude Code's prompt is on the live screen, so that a view scrolled up can keep
//! showing it. Read from the screen alone: the text cursor stands in a box between two rules
//! that span the screen, whose first row starts with a prompt mark; the footer and any menu
//! are under it.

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
    if !model.mode().contains(TermMode::SHOW_CURSOR) {
        return None;
    }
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
    (starts_prompt(&model.line_text(top + 1)) && (top + 2..bottom).all(continues))
        .then_some(Found { top, bottom })
}

/// The live rows from the box's upper rule to the last one with anything under it. `None` when
/// unsure: no cursor, or no box around it.
pub fn prompt_box(model: &TermModel) -> Option<Range<Line>> {
    let found = find(model)?;
    let last = (found.bottom..rows(model))
        .rev()
        .find(|l| !model.line_text(*l).is_empty())
        .unwrap_or(found.bottom);
    Some(Line(found.top)..Line(last + 1))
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

#[cfg(test)]
#[path = "prompt_box/tests.rs"]
mod tests;
