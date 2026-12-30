//! Which row of the pane shows which line of the screen. Claude's prompt area is drawn on the
//! bottom edge, with the screen's empty rows above it instead of under it.

use super::TermModel;
use super::find::Mark;
use super::prompt_box::prompt_area;
use super::snapshot::Snapshot;

/// The lines from `start` on are drawn `gap` rows lower. The default draws every line in its row.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RowMap {
    start: i32,
    gap: i32,
}

impl RowMap {
    /// The map for a terminal that runs Claude, which the caller has to know. A view scrolled
    /// up, and a screen without a found start, are drawn as they are.
    pub fn claude(model: &TermModel) -> Self {
        if model.display_offset() != 0 {
            return Self::default();
        }
        let lines = model.size().lines;
        prompt_area(model)
            .and_then(|area| {
                let gap = i32::try_from(lines.checked_sub(area.end)?).ok()?;
                let start = i32::try_from(area.start).ok()?;
                (gap > 0).then_some(Self { start, gap })
            })
            .unwrap_or_default()
    }

    /// The first line under the empty rows; `None` where there are none.
    pub fn area_start(self) -> Option<usize> {
        (self.gap > 0).then(|| usize::try_from(self.start).ok())?
    }

    /// The row that shows `line`.
    pub fn row(self, line: i32) -> i32 {
        if line < self.start {
            line
        } else {
            line + self.gap
        }
    }

    /// The line that `row` shows; `None` for an empty row above the prompt area.
    pub fn line(self, row: i32) -> Option<i32> {
        if row < self.start {
            Some(row)
        } else {
            (row >= self.start + self.gap).then(|| row - self.gap)
        }
    }

    /// Moves what is drawn of the screen to its rows.
    pub fn place(self, snap: &mut Snapshot, marks: &mut [Mark]) {
        for row in &mut snap.rows {
            row.row = self.row(row.row);
        }
        if let Some(cursor) = &mut snap.cursor {
            cursor.row = self.row(cursor.row);
        }
        for mark in marks {
            mark.row = self.row(mark.row);
        }
    }
}
