//! Folding Claude Code's full output in the drawing (ADR-0034). Read from the terminal's text
//! alone, which is never changed. A part whose end is not clear is not folded.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use super::TermModel;
use super::colors::Palette;
use super::find::Mark;
use super::fold_box::{self, Boxed};
use super::prompt_box::prompt_area;
use super::snapshot::{CursorSnap, RowSnap, Seg, Snapshot, row_snaps};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::vte::ansi::{Color, NamedColor};

/// Marks the newest line of the scrollback while output is read. No program can set this colour.
const MARK: Color = Color::Named(NamedColor::DimForeground);

/// A part that can fold: its lines, and how many of them a folded one shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub lines: Range<i32>,
    pub keep: usize,
}

impl Part {
    /// The same for this part while output scrolls it up, until the scrollback is full.
    pub fn id(&self, model: &TermModel) -> i64 {
        let history = model.term().grid().history_size();
        i64::from(self.lines.start) + i64::try_from(history).unwrap_or(0)
    }
}

/// What one row of the pane shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoldRow {
    Line(i32),
    /// The row under a folded part that stands for its other lines.
    More {
        head: i32,
        hidden: usize,
    },
    /// The row over (`up`) or under a box's text, for its `more` lines there.
    Edge {
        head: i32,
        up: bool,
        more: usize,
    },
}

fn indent(text: &str) -> usize {
    text.chars().take_while(|c| *c == ' ').count()
}

fn history(model: &TermModel) -> i32 {
    i32::try_from(model.history_size()).unwrap_or(i32::MAX)
}

pub(super) fn screen(model: &TermModel) -> i32 {
    i32::try_from(model.size().lines).unwrap_or(i32::MAX)
}

/// The prompt area or dialog, in screen lines.
pub(super) fn area(model: &TermModel) -> Option<Range<i32>> {
    let area = prompt_area(model)?;
    Some(i32::try_from(area.start).ok()?..i32::try_from(area.end).ok()?)
}

/// The lines from `from` on that belong to it: blank, or indented by `by`. `None` when nothing
/// shows where they end. A command's header ends at its output mark; an output mark inside
/// thinking or a message means a header was missed (a running one blinks), so those are unsure.
fn body(model: &TermModel, from: i32, stop: i32, by: usize, stop_known: bool) -> Option<i32> {
    let mut end = from;
    for l in from..stop {
        let text = model.line_text(l);
        if text.is_empty() {
            continue;
        }
        let mark = text.starts_with("  ⎿");
        if indent(&text) < by || (by > 5 && mark) {
            return Some(end);
        }
        if by < 5 && mark {
            return None;
        }
        end = l + 1;
    }
    stop_known.then_some(end)
}

/// Commands, their output, agent messages and thinking text. Answers, edits, the user's
/// prompts, the prompt area, dialogs and the transcript view are never parts.
pub fn parts(model: &TermModel) -> Vec<Part> {
    let area = area(model);
    let stop = area.as_ref().map_or(screen(model), |a| a.start);
    let known = area.is_some();
    let top = -history(model);
    if (0..screen(model)).any(|l| model.line_text(l).contains("Showing detailed transcript")) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut l = top;
    while l < stop {
        let text = model.line_text(l);
        let command = text.starts_with("● Bash(") || text.starts_with("● PowerShell(");
        let (by, keep) = if command {
            (6, 2)
        } else if ["∴ ", "● Agent \"", "● Message from @"]
            .iter()
            .any(|mark| text.starts_with(mark))
        {
            (2, 1)
        } else {
            l += 1;
            continue;
        };
        let Some(end) = body(model, l + 1, stop, by, known) else {
            l += 1;
            continue;
        };
        out.push(Part {
            lines: l..end,
            keep,
        });
        l = end;
        if command
            && l < stop
            && model.line_text(l).starts_with("  ⎿")
            && let Some(end) = body(model, l + 1, stop, 5, known)
        {
            out.push(Part {
                lines: l..end,
                keep: 3,
            });
            l = end;
        }
    }
    // Only what hides two rows or more.
    out.retain(|p| p.lines.len() >= p.keep + 2);
    out
}

/// The lines the folded parts hide, top first.
pub(super) fn hidden(model: &TermModel) -> Vec<Range<i32>> {
    parts(model)
        .into_iter()
        .filter(|p| !model.open_parts().contains(&p.id(model)))
        .map(|p| {
            let kept = i32::try_from(p.keep).unwrap_or(0);
            p.lines.start + kept..p.lines.end
        })
        .collect()
}

/// Every row of the folded text from the top of the scrollback to the bottom of the screen, each
/// with the last terminal line it stands for.
fn items(model: &TermModel, open: &HashSet<i64>) -> Vec<(FoldRow, i32)> {
    let mut parts = parts(model).into_iter().peekable();
    let mut items = Vec::new();
    let mut l = -history(model);
    while l < screen(model) {
        match parts.next_if(|p| p.lines.start == l) {
            Some(p) if !open.contains(&p.id(model)) => {
                items.extend((l..).take(p.keep).map(|l| (FoldRow::Line(l), l)));
                let hidden = p.lines.len() - p.keep;
                items.push((FoldRow::More { head: l, hidden }, p.lines.end - 1));
                l = p.lines.end;
            }
            Some(p) if let Some(view) = fold_box::view(model, &p) => {
                let head = p.lines.start;
                let top = head + i32::try_from(view.top).unwrap_or(0);
                let below = p.lines.len() - view.top - view.rows;
                let up = FoldRow::Edge {
                    head,
                    up: true,
                    more: view.top,
                };
                items.push((up, (top - 1).max(head)));
                items.extend((top..).take(view.rows).map(|l| (FoldRow::Line(l), l)));
                let down = FoldRow::Edge {
                    head,
                    up: false,
                    more: below,
                };
                items.push((down, p.lines.end - 1));
                l = p.lines.end;
            }
            _ => {
                items.push((FoldRow::Line(l), l));
                l += 1;
            }
        }
    }
    items
}

/// How many of `items` are above the prompt area that starts on `start`.
fn above(items: &[(FoldRow, i32)], start: i32) -> usize {
    items.iter().take_while(|(_, line)| *line < start).count()
}

/// The rows of the pane with every part folded but the open ones. The prompt area stays on the
/// bottom edge; `None` is an empty row.
pub fn layout(model: &TermModel) -> Vec<Option<FoldRow>> {
    let rows = model.size().lines;
    let scrolled = i32::try_from(model.display_offset()).unwrap_or(0);
    let area = area(model).filter(|_| scrolled == 0);
    let mut items = items(model, model.open_parts());
    // Scrolled up, the last row is the one that held the line the terminal ends the view on.
    let last = screen(model) - 1 - scrolled;
    let upto = match &area {
        Some(area) => above(&items, area.start),
        None => items
            .iter()
            .position(|(_, line)| *line > last)
            .unwrap_or(items.len()),
    };
    if area.is_some() {
        items.truncate(upto);
    }
    let bottom: Vec<FoldRow> = area.map_or_else(Vec::new, |a| a.map(FoldRow::Line).collect());
    let room = rows.saturating_sub(bottom.len());
    let from = upto.saturating_sub(room);
    let mut pane: Vec<Option<FoldRow>> = items
        .into_iter()
        .skip(from)
        .take(room)
        .map(|(row, _)| Some(row))
        .collect();
    pane.resize(room, None);
    pane.extend(bottom.into_iter().map(Some));
    pane.truncate(rows);
    pane
}

/// What a click changed, to take it back when it turns out to be a double click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Toggled {
    id: i64,
    offset: usize,
    boxed: Option<Boxed>,
}

pub(super) fn flip(model: &mut TermModel, id: i64) {
    if let Some(open) = model.fold.as_mut()
        && !open.remove(&id)
    {
        open.insert(id);
    }
}

fn scroll_to(model: &mut TermModel, offset: usize) {
    let to = i32::try_from(offset).unwrap_or(i32::MAX);
    let from = i32::try_from(model.display_offset()).unwrap_or(0);
    model.scroll_lines(to - from);
}

/// Scrolls so that the row of the folded text that `wanted` picks is on the pane row `at`, as
/// far as that leaves no blank rows under the text.
pub(super) fn keep_row(model: &mut TermModel, at: usize, wanted: impl Fn(FoldRow) -> bool) {
    let items = items(model, model.open_parts());
    if let Some(found) = items.iter().position(|(r, _)| wanted(*r)) {
        scroll_from(model, &items, found.saturating_sub(at));
    }
}

/// Scrolls so that the pane starts at the item `from`.
fn scroll_from(model: &mut TermModel, items: &[(FoldRow, i32)], from: usize) {
    let rows = model.size().lines;
    let (end, room) = area(model).map_or((items.len(), rows), |a| {
        (above(items, a.start), rows.saturating_sub(a.len()))
    });
    let offset = if from + room >= end {
        0
    } else {
        let last = items.get(from + rows - 1).or(items.last());
        last.map_or(0, |(_, line)| {
            usize::try_from(screen(model) - 1 - line).unwrap_or(0)
        })
    };
    scroll_to(model, offset);
}

/// Opens or folds the part on the pane row `at` of `shown` (the last [`layout`]), keeping that
/// row where it is. `None` when there is no part there.
pub fn toggle(model: &mut TermModel, shown: &[Option<FoldRow>], at: usize) -> Option<Toggled> {
    let row = (*shown.get(at)?)?;
    let part = part_at(model, row)?;
    let id = part.id(model);
    let before = Toggled {
        id,
        offset: model.display_offset(),
        boxed: model.boxes.get(&id).copied(),
    };
    flip(model, id);
    if model.open_parts().contains(&id) {
        fold_box::opened(model, &part);
    }
    let head = part.lines.start;
    let items = items(model, model.open_parts());
    let of_part = |r: FoldRow| match r {
        FoldRow::Line(l) => part.lines.contains(&l),
        FoldRow::More { head: h, .. } | FoldRow::Edge { head: h, .. } => h == head,
    };
    let first = items.iter().position(|(r, _)| of_part(*r))?;
    let shows = items[first..]
        .iter()
        .take_while(|(r, _)| of_part(*r))
        .count();
    let boxed = matches!(items[first].0, FoldRow::Edge { .. });
    let kept = items[first..first + shows]
        .iter()
        .position(|(r, _)| *r == row);
    let within = kept.unwrap_or_else(|| match row {
        FoldRow::Line(l) => usize::try_from(l - head).unwrap_or(0),
        FoldRow::More { .. } => part.keep + usize::from(boxed),
        FoldRow::Edge { up, .. } => {
            if up {
                0
            } else {
                shows
            }
        }
    });
    let from = (first + within.min(shows.saturating_sub(1))).saturating_sub(at);
    scroll_from(model, &items, from);
    Some(before)
}

/// Takes back a [`toggle`].
pub fn undo(model: &mut TermModel, toggled: Toggled) {
    flip(model, toggled.id);
    match toggled.boxed {
        Some(boxed) => model.boxes.insert(toggled.id, boxed),
        None => model.boxes.remove(&toggled.id),
    };
    scroll_to(model, toggled.offset);
}

impl TermModel {
    /// Set for a Claude that Kiln started with full output; its open parts start folded.
    pub(super) fn set_full_output(&mut self, on: bool) {
        self.fold = on.then(HashSet::new);
        self.boxes.clear();
    }

    /// Whether the screen in front is drawn folded, if Claude runs.
    pub fn folds(&self) -> bool {
        self.fold.is_some() && !self.mode().contains(TermMode::ALT_SCREEN)
    }

    /// [`Self::scroll_lines`] by rows of the folded pane.
    pub fn scroll_rows(&mut self, delta: i32) {
        if !self.folds() {
            return self.scroll_lines(delta);
        }
        let items = items(self, self.open_parts());
        let ending_on = |line: i32| {
            items
                .iter()
                .position(|(_, last)| *last > line)
                .unwrap_or(items.len())
        };
        let bottom = area(self).map_or(items.len(), |a| above(&items, a.end));
        let offset = i32::try_from(self.display_offset()).unwrap_or(0);
        let now = if offset == 0 {
            bottom
        } else {
            ending_on(screen(self) - 1 - offset)
        };
        let top = self.size().lines.min(bottom);
        let by = usize::try_from(delta.unsigned_abs()).unwrap_or(usize::MAX);
        let to = if delta > 0 {
            now.saturating_sub(by).max(top.min(now))
        } else {
            now.saturating_add(by)
        };
        let offset = if to >= bottom {
            0
        } else {
            let last = to.checked_sub(1).and_then(|at| items.get(at));
            last.map_or(0, |(_, line)| {
                usize::try_from(screen(self) - 1 - line).unwrap_or(0)
            })
        };
        scroll_to(self, offset);
    }

    /// Feeds the parser and moves the open parts' ids by the lines the full scrollback dropped.
    /// All fold again when that cannot be told, as after the scrollback was cleared.
    pub(super) fn keeping_open(&mut self, feed: impl FnOnce(&mut Self)) {
        let held =
            self.fold.as_ref().is_some_and(|open| !open.is_empty()) || !self.boxes.is_empty();
        let watched = held
            && !self.mode().contains(TermMode::ALT_SCREEN)
            && self.term().grid().history_size() > 0;
        if !watched {
            return feed(self);
        }
        let newest = Point::new(Line(-1), Column(0));
        let had = self.term().grid()[newest].underline_color();
        let before = self.term().grid().history_size();
        self.term_mut().grid_mut()[newest].set_underline_color(Some(MARK));
        feed(self);
        if self.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        let now = self.term().grid().history_size();
        let found = (1..=i32::try_from(now).unwrap_or(0)).find(|&up| {
            self.term().grid()[Point::new(Line(-up), Column(0))].underline_color() == Some(MARK)
        });
        let Some(up) = found else {
            if let Some(open) = self.fold.as_mut() {
                open.clear();
            }
            self.boxes.clear();
            return;
        };
        self.term_mut().grid_mut()[Point::new(Line(-up), Column(0))].set_underline_color(had);
        let pushed = i64::from(up - 1);
        let grew = i64::try_from(now).unwrap_or(0) - i64::try_from(before).unwrap_or(0);
        let dropped = pushed - grew;
        if dropped > 0 {
            if let Some(open) = self.fold.as_mut() {
                *open = open
                    .iter()
                    .map(|id| id - dropped)
                    .filter(|id| *id >= 0)
                    .collect();
            }
            self.boxes = std::mem::take(&mut self.boxes)
                .into_iter()
                .map(|(id, boxed)| (id - dropped, boxed))
                .filter(|(id, _)| *id >= 0)
                .collect();
        }
    }

    /// Runs a resize, which rewraps lines, and keeps the same parts open by their order.
    pub(super) fn reopening(&mut self, resize: impl FnOnce(&mut Self)) {
        if self.fold.as_ref().is_none_or(HashSet::is_empty) && self.boxes.is_empty() {
            return resize(self);
        }
        let open = |m: &Self| -> Vec<(bool, Option<Boxed>)> {
            parts(m)
                .iter()
                .map(|p| {
                    let id = p.id(m);
                    (m.open_parts().contains(&id), m.boxes.get(&id).copied())
                })
                .collect()
        };
        let before = open(self);
        resize(self);
        let after = parts(self);
        let mut ids = HashSet::new();
        let mut boxes = HashMap::new();
        if after.len() == before.len() {
            for (p, (open, boxed)) in after.iter().zip(before) {
                let id = p.id(self);
                if open {
                    ids.insert(id);
                }
                boxes.extend(boxed.map(|b| (id, b)));
            }
        }
        if self.fold.is_some() {
            self.fold = Some(ids);
        }
        self.boxes = boxes;
    }

    pub(super) fn open_parts(&self) -> &HashSet<i64> {
        static NONE: std::sync::LazyLock<HashSet<i64>> = std::sync::LazyLock::new(HashSet::new);
        self.fold.as_ref().unwrap_or(&NONE)
    }
}

/// The part a click on a row showing `row` opens or folds.
pub fn part_at(model: &TermModel, row: FoldRow) -> Option<Part> {
    let line = match row {
        FoldRow::Line(l) => l,
        FoldRow::More { head, .. } | FoldRow::Edge { head, .. } => head,
    };
    parts(model).into_iter().find(|p| p.lines.contains(&line))
}

/// The snapshot of a folded pane: `rows` of [`layout`], with `more` as the colour of the rows
/// that stand for hidden lines. `marks`, numbered by line, move to the rows
/// that show their lines.
pub fn snapshot(
    model: &TermModel,
    rows: &[Option<FoldRow>],
    marks: &mut Vec<Mark>,
    pal: &Palette,
) -> Snapshot {
    let scrolled = i32::try_from(model.display_offset()).unwrap_or(0);
    let row_of = |line: i32| {
        let at = rows.iter().position(|r| *r == Some(FoldRow::Line(line)))?;
        i32::try_from(at).ok()
    };
    let mut drawn = Vec::new();
    for (row, shown) in (0i32..).zip(rows) {
        match *shown {
            Some(FoldRow::Line(l)) => {
                for mut snap in row_snaps(model, l..l + 1, 0, pal) {
                    snap.row = row;
                    drawn.push(snap);
                }
            }
            Some(other) => {
                let text = match other {
                    FoldRow::More { hidden, .. } => format!("… +{hidden} lines"),
                    FoldRow::Edge { up: true, more, .. } => format!("↑ {more} more"),
                    FoldRow::Edge { more, .. } => format!("↓ {more} more"),
                    FoldRow::Line(_) => continue,
                };
                drawn.push(RowSnap {
                    row,
                    segs: vec![Seg {
                        col: 5,
                        cells: text.chars().count(),
                        text,
                        fg: pal.fg,
                        bold: false,
                        italic: true,
                        underline: false,
                        strike: false,
                        wide: false,
                    }],
                    ..Default::default()
                });
            }
            None => {}
        }
    }
    marks.retain_mut(|m| row_of(m.row).map(|row| m.row = row).is_some());
    let mode = model.mode();
    let cur = model.term().grid().cursor.point;
    let cursor = row_of(cur.line.0)
        .filter(|_| scrolled == 0 && mode.contains(TermMode::SHOW_CURSOR))
        .map(|row| CursorSnap {
            col: cur.column.0,
            row,
            shape: model.term().cursor_style().shape,
        });
    Snapshot {
        rows: drawn,
        cursor,
        mode,
        display_offset: model.display_offset(),
        history: model.history_size(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::GridSize;

    fn model(lines: &[&str]) -> TermModel {
        let size = GridSize {
            cols: 40,
            lines: 40,
        };
        let mut m = TermModel::new(size, 1000);
        m.feed(lines.join("\r\n").as_bytes());
        m
    }

    const RUN: [&str; 6] = [
        "● Bash(seq 1 5)",
        "  ⎿  1",
        "     2",
        "     3",
        "     4",
        "     5",
    ];

    fn shown(m: &TermModel) -> Vec<String> {
        layout(m)
            .into_iter()
            .map(|r| match r {
                Some(FoldRow::Line(l)) => m.line_text(l),
                Some(FoldRow::More { hidden, .. }) => format!("+{hidden}"),
                Some(FoldRow::Edge { up, more, .. }) => {
                    format!("{}{more}", if up { "^" } else { "v" })
                }
                None => String::new(),
            })
            .take_while(|t| !t.is_empty())
            .collect()
    }

    #[test]
    fn a_click_opens_only_its_part_and_the_answer_stays() {
        let answer = ["● a long", "  answer", "  of", "  five", "  rows"];
        let text = [&RUN[..], &RUN[..], &answer[..], &["❯ next"]].concat();
        let mut m = model(&text);
        m.set_full_output(true);
        let parts = parts(&m);
        assert_eq!(parts.len(), 2, "{parts:?}");
        let folded = [&RUN[..1], &["  ⎿  1", "     2", "     3", "+2"]].concat();
        let all = shown(&m);
        assert_eq!(all[..10], [&folded[..], &folded[..]].concat());
        assert_eq!(all[10..15], answer);
        let rows = layout(&m);
        let at = rows
            .iter()
            .position(|r| *r == Some(FoldRow::Line(parts[1].lines.start)))
            .expect("a row");
        toggle(&mut m, &rows, at).expect("a part");
        let open = shown(&m);
        assert_eq!(open[..5], folded[..]);
        assert_eq!(open[5..11], RUN);
    }

    fn run(output: usize) -> Vec<String> {
        std::iter::once("● Bash(seq)".to_owned())
            .chain((0..output).map(|i| {
                let mark = if i == 0 { "  ⎿  " } else { "     " };
                format!("{mark}{i}")
            }))
            .collect()
    }

    fn filled(lines: &[String], rows: usize) -> TermModel {
        let size = GridSize {
            cols: 40,
            lines: rows,
        };
        let mut m = TermModel::new(size, 1000);
        m.feed(lines.join("\r\n").as_bytes());
        m.set_full_output(true);
        m
    }

    #[test]
    fn two_long_outputs_fold_and_a_click_opens_the_second_only() {
        let answer: Vec<String> = std::iter::once("● answer".to_owned())
            .chain((1..20).map(|i| format!("  row {i}")))
            .collect();
        let mut text = [run(40), run(40), answer.clone()].concat();
        text.push("❯ next".to_owned());
        let mut m = filled(&text, 40);
        let rows = layout(&m);
        let before = shown(&m);
        let mores: Vec<usize> = (0..rows.len())
            .filter(|&i| matches!(rows[i], Some(FoldRow::More { hidden: 37, .. })))
            .collect();
        assert_eq!(mores.len(), 2, "{before:?}");
        assert!(answer.iter().all(|a| before.contains(a)), "{before:?}");
        toggle(&mut m, &rows, mores[1]).expect("a part");
        let opened = layout(&m);
        assert_eq!(opened[mores[0]], rows[mores[0]]);
        assert_eq!(
            opened[..mores[1]],
            rows[..mores[1]],
            "the clicked row stays"
        );
        assert!(m.display_offset() > 0, "the end is below the pane");
        let more = |r: &&Option<FoldRow>| matches!(r, Some(FoldRow::More { .. }));
        assert_eq!(opened.iter().filter(more).count(), 1);
        toggle(&mut m, &opened, mores[1]).expect("a part");
        assert_eq!(shown(&m), before);
        assert_eq!(m.display_offset(), 0);
    }

    #[test]
    fn an_opened_part_stays_open_while_output_arrives() {
        let mut text = run(20);
        text.push("❯ next".to_owned());
        let mut m = filled(&text, 12);
        let rows = layout(&m);
        let at = rows
            .iter()
            .position(|r| matches!(r, Some(FoldRow::More { .. })))
            .expect("folded");
        toggle(&mut m, &rows, at).expect("a part");
        m.scroll_to_bottom();
        let more: String = (0..10).map(|i| format!("\r\nnew {i}")).collect();
        m.feed(more.as_bytes());
        let pane = shown(&m);
        assert!(pane.iter().all(|t| !t.starts_with('+')), "{pane:?}");
        assert_eq!(m.display_offset(), 0);
        assert!(pane.contains(&"new 9".to_owned()), "{pane:?}");
    }

    fn open_flags(m: &TermModel) -> Vec<bool> {
        parts(m)
            .iter()
            .map(|p| m.open_parts().contains(&p.id(m)))
            .collect()
    }

    fn two_with_the_second_open(scrollback: usize) -> TermModel {
        let filler: Vec<String> = (0..25).map(|i| format!("filler {i}")).collect();
        let mut text = [filler, run(8), run(8)].concat();
        text.push("❯ next".to_owned());
        let size = GridSize {
            cols: 40,
            lines: 12,
        };
        let mut m = TermModel::new(size, scrollback);
        m.feed(text.join("\r\n").as_bytes());
        m.set_full_output(true);
        let rows = layout(&m);
        let at = rows
            .iter()
            .rposition(|r| matches!(r, Some(FoldRow::More { .. })))
            .expect("folded");
        toggle(&mut m, &rows, at).expect("a part");
        m.scroll_to_bottom();
        assert_eq!(open_flags(&m), [false, true]);
        m
    }

    #[test]
    fn an_opened_part_stays_the_same_one_when_full_scrollback_drops_lines() {
        let mut m = two_with_the_second_open(40);
        for i in 0..14 {
            m.feed(format!("\r\nnew {i}").as_bytes());
            assert_eq!(open_flags(&m), [false, true], "after line {i}");
        }
    }

    #[test]
    fn a_cleared_scrollback_leaves_no_other_part_open() {
        let mut m = two_with_the_second_open(1000);
        let again = [run(8), run(8), run(8)].concat().join("\r\n");
        m.feed(format!("\x1b[H\x1b[2J\x1b[3J{again}\r\n❯ next").as_bytes());
        assert_eq!(open_flags(&m), [false, false, false]);
    }

    #[test]
    fn a_new_width_keeps_the_same_part_open() {
        let mut m = two_with_the_second_open(1000);
        for cols in [20, 60] {
            m.resize(GridSize { cols, lines: 12 });
            assert_eq!(open_flags(&m), [false, true], "{cols} columns");
        }
    }

    #[test]
    fn every_scrolled_row_changes_the_pane() {
        let filler: Vec<String> = (0..25).map(|i| format!("filler {i}")).collect();
        let after: Vec<String> = (0..15).map(|i| format!("after {i}")).collect();
        let text = [filler, run(100), after].concat();
        let mut m = filled(&text, 12);
        let mut last = shown(&m);
        for step in 0..20 {
            m.scroll_rows(1);
            let pane = shown(&m);
            assert_ne!(pane, last, "step {step} up");
            last = pane;
        }
        for step in 0..20 {
            m.scroll_rows(-1);
            let pane = shown(&m);
            assert_ne!(pane, last, "step {step} down");
            last = pane;
        }
        assert_eq!(m.display_offset(), 0);
        m.scroll_rows(1000);
        assert_eq!(shown(&m)[0], "filler 0");
    }

    #[test]
    fn full_screen_and_a_terminal_without_full_output_do_not_fold() {
        let mut m = filled(&run(10), 40);
        assert!(m.folds());
        m.feed(b"\x1b[?1049h");
        assert!(!m.folds());
        m.feed(b"\x1b[?1049l");
        m.agent_gone();
        assert!(!m.folds());
    }

    #[test]
    fn thinking_over_a_header_that_blinked_off_is_whole() {
        let text = [
            "∴ thinking",
            "  more",
            "  Bash(seq 1 5)",
            "  ⎿  1",
            "     2",
            "❯ next",
        ];
        assert_eq!(parts(&model(&text)), []);
    }

    #[test]
    fn a_part_without_an_end_and_an_edit_are_whole() {
        assert_eq!(parts(&model(&RUN)), []);
        let edit = [
            "● Update(a.rs)",
            "  ⎿  Added 3 lines",
            "     1 +a",
            "     2 +b",
            "     3 +c",
            "     4 +d",
            "❯ next",
        ];
        assert_eq!(parts(&model(&edit)), []);
    }
}
