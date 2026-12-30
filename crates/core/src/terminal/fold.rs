//! Folding Claude Code's full output in the drawing (ADR-0034). Read from the terminal's text
//! alone, which is never changed. A part whose end is not clear is not folded.

use std::collections::HashSet;
use std::ops::Range;

use super::TermModel;
use super::colors::Palette;
use super::find::Mark;
use super::prompt_box::prompt_area;
use super::snapshot::{CursorSnap, RowSnap, Seg, Snapshot, row_snaps};
use alacritty_terminal::term::TermMode;

/// A part that can fold: its lines, and how many of them a folded one shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub lines: Range<i32>,
    pub keep: usize,
}

impl Part {
    /// The same for this part while output scrolls it up, until the scrollback is full.
    pub fn id(&self, model: &TermModel) -> i64 {
        i64::from(self.lines.start) + i64::try_from(model.history_size()).unwrap_or(0)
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
}

fn indent(text: &str) -> usize {
    text.chars().take_while(|c| *c == ' ').count()
}

fn history(model: &TermModel) -> i32 {
    i32::try_from(model.history_size()).unwrap_or(i32::MAX)
}

fn screen(model: &TermModel) -> i32 {
    i32::try_from(model.size().lines).unwrap_or(i32::MAX)
}

/// The prompt area or dialog, in screen lines.
fn area(model: &TermModel) -> Option<Range<i32>> {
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

/// The rows of the pane with every part folded but those in `open` (see [`Part::id`]). The
/// prompt area stays on the bottom edge; `None` is an empty row.
pub fn layout(model: &TermModel, open: &HashSet<i64>) -> Vec<Option<FoldRow>> {
    let rows = model.size().lines;
    let scrolled = i32::try_from(model.display_offset()).unwrap_or(0);
    let area = area(model).filter(|_| scrolled == 0);
    let end = area.as_ref().map_or(screen(model), |a| a.start);
    let mut parts = parts(model).into_iter().peekable();
    let mut items = Vec::new();
    let mut l = -history(model);
    while l < end {
        match parts.next_if(|p| p.lines.start == l) {
            Some(p) if !open.contains(&p.id(model)) => {
                items.extend((l..).take(p.keep).map(FoldRow::Line));
                items.push(FoldRow::More {
                    head: l,
                    hidden: p.lines.len() - p.keep,
                });
                l = p.lines.end;
            }
            _ => {
                items.push(FoldRow::Line(l));
                l += 1;
            }
        }
    }
    let bottom: Vec<FoldRow> = area.map_or_else(Vec::new, |a| a.map(FoldRow::Line).collect());
    let room = rows.saturating_sub(bottom.len());
    // Scrolled up, the last row is the one that held the line the terminal ends the view on.
    let last = screen(model) - 1 - scrolled;
    let after = |r: &FoldRow| match *r {
        FoldRow::Line(l) => l > last,
        FoldRow::More { head, .. } => head > last,
    };
    let upto = if scrolled == 0 {
        items.len()
    } else {
        items.iter().position(after).unwrap_or(items.len())
    };
    let from = upto.saturating_sub(room);
    let mut pane: Vec<Option<FoldRow>> =
        items.into_iter().skip(from).take(room).map(Some).collect();
    pane.resize(room, None);
    pane.extend(bottom.into_iter().map(Some));
    pane.truncate(rows);
    pane
}

/// The part a click on a row showing `row` opens or folds.
pub fn part_at(model: &TermModel, row: FoldRow) -> Option<Part> {
    let line = match row {
        FoldRow::Line(l) => l,
        FoldRow::More { head, .. } => head,
    };
    parts(model).into_iter().find(|p| p.lines.contains(&line))
}

/// The snapshot of a folded pane: `rows` of [`layout`], with `more` as the colour of the rows
/// that stand for hidden lines. `marks` of the unfolded view move to the rows of their lines.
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
            Some(FoldRow::More { hidden, .. }) => {
                let text = format!("… +{hidden} lines");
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
    marks.retain_mut(|m| row_of(m.row - scrolled).map(|row| m.row = row).is_some());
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

    fn shown(m: &TermModel, open: &HashSet<i64>) -> Vec<String> {
        layout(m, open)
            .into_iter()
            .map(|r| match r {
                Some(FoldRow::Line(l)) => m.line_text(l),
                Some(FoldRow::More { hidden, .. }) => format!("+{hidden}"),
                None => String::new(),
            })
            .take_while(|t| !t.is_empty())
            .collect()
    }

    #[test]
    fn a_click_opens_only_its_part_and_the_answer_stays() {
        let answer = ["● a long", "  answer", "  of", "  five", "  rows"];
        let text = [&RUN[..], &RUN[..], &answer[..], &["❯ next"]].concat();
        let m = model(&text);
        let parts = parts(&m);
        assert_eq!(parts.len(), 2, "{parts:?}");
        let folded = [&RUN[..1], &["  ⎿  1", "     2", "     3", "+2"]].concat();
        let all = shown(&m, &HashSet::new());
        assert_eq!(all[..10], [&folded[..], &folded[..]].concat());
        assert_eq!(all[10..15], answer);
        let second = part_at(&m, FoldRow::Line(parts[1].lines.start)).expect("a part");
        let open = shown(&m, &HashSet::from([second.id(&m)]));
        assert_eq!(open[..5], folded[..]);
        assert_eq!(open[5..11], RUN);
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
