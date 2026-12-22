//! Pixel-smooth scrolling: converts fractional pixel deltas into whole line
//! scrolls (applied to alacritty's `display_offset`) plus a sub-line offset.

use super::keys::{KeyMods, encode_key};
use super::mouse::{self, Cell, MouseAction, MouseButtonKind, MouseMods};
use super::{TermMode, TermModel};

/// Sub-line scroll state kept by a view (not by the terminal).
///
/// Convention: positive delta scrolls towards history (content moves down).
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct PixelScroll {
    /// Sub-line offset in pixels, always in `[0, line_height)`; 0 whenever the
    /// viewport is pinned at the top or bottom of the history.
    pub frac: f32,
}

impl PixelScroll {
    /// Applies `delta_px` and returns the change in `display_offset` lines.
    /// `display_offset` is the current offset (0 = bottom), `history` the
    /// number of scrollback lines available.
    pub fn apply(
        &mut self,
        delta_px: f32,
        line_height: f32,
        display_offset: usize,
        history: usize,
    ) -> i32 {
        if line_height <= 0.0 {
            return 0;
        }
        let max = history as f32 * line_height;
        let total = (display_offset as f32 * line_height + self.frac + delta_px).clamp(0.0, max);
        let mut lines = (total / line_height).floor() as usize;
        let mut frac = total - lines as f32 * line_height;
        if lines >= history {
            lines = history;
            frac = 0.0;
        }
        if frac < 1e-3 {
            frac = 0.0;
        }
        self.frac = frac;
        lines as i32 - display_offset as i32
    }

    /// Drops the sub-line offset (e.g. when output snaps the view to bottom).
    pub fn reset(&mut self) {
        self.frac = 0.0;
    }
}

/// Accumulates deltas into whole steps (used for wheel reports to TUIs).
#[derive(Debug, Default, Clone, Copy)]
pub struct StepAccumulator {
    rest: f32,
}

impl StepAccumulator {
    /// Returns whole steps (positive = up) for a pixel delta.
    pub fn push(&mut self, delta_px: f32, step_px: f32) -> i32 {
        if step_px <= 0.0 {
            return 0;
        }
        self.rest += delta_px;
        let steps = (self.rest / step_px).trunc();
        self.rest -= steps * step_px;
        steps as i32
    }
}

/// The scrollbar thumb of a terminal with scrollback: where it sits on a track of `track` pixels
/// (top = oldest line, bottom = the live screen).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Thumb {
    pub top: f32,
    pub height: f32,
    track: f32,
    history: usize,
}

impl Thumb {
    /// `None` without scrollback (always the case on the alternate screen) or without room.
    pub fn new(
        history: usize,
        rows: usize,
        display_offset: usize,
        track: f32,
        min_height: f32,
    ) -> Option<Self> {
        if history == 0 || track <= 0.0 {
            return None;
        }
        let height = (track * rows as f32 / (history + rows) as f32)
            .max(min_height)
            .min(track);
        let above = history - display_offset.min(history);
        let top = (track - height) * above as f32 / history as f32;
        Some(Self {
            top,
            height,
            track,
            history,
        })
    }

    /// The `display_offset` that puts the thumb's top edge at `top`.
    pub fn offset_at(&self, top: f32) -> usize {
        let travel = self.track - self.height;
        if travel <= 0.0 {
            return 0;
        }
        let above = (top / travel).clamp(0.0, 1.0) * self.history as f32;
        self.history - above.round() as usize
    }
}

/// What a wheel event turned into for a terminal (see [`WheelRouter::route`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WheelOutcome {
    /// Nothing to do (sub-step motion, or no scrollback).
    None,
    /// The viewport moved by this many lines (positive = towards history).
    Scrolled(i32),
    /// Mouse-wheel reports to write to the program (the program has mouse mode on).
    Report(Vec<u8>),
    /// Cursor-key presses to write (alternate screen with alternate scroll, no mouse mode).
    Keys(Vec<u8>),
}

/// Routes wheel deltas the way the terminal view does: mouse reports for TUIs that enabled
/// mouse mode (unless Shift is held), arrow keys on the alternate screen, scrollback otherwise.
/// Kept in core so the behaviour is unit-tested without a window.
#[derive(Debug, Default, Clone, Copy)]
pub struct WheelRouter {
    pub pixel: PixelScroll,
    steps: StepAccumulator,
}

impl WheelRouter {
    /// `dy` is the pixel delta (positive = up / towards history), `cell` the cell under the
    /// pointer. Scrollback moves are applied to `model`.
    pub fn route(
        &mut self,
        model: &mut TermModel,
        dy: f32,
        line_height: f32,
        mods: MouseMods,
        cell: Cell,
    ) -> WheelOutcome {
        let mode = model.mode();
        if mode.intersects(TermMode::MOUSE_MODE) && !mods.shift {
            let steps = self.steps.push(dy, line_height);
            let button = if steps > 0 {
                MouseButtonKind::WheelUp
            } else {
                MouseButtonKind::WheelDown
            };
            let sgr = mode.contains(TermMode::SGR_MOUSE);
            let mut out = Vec::new();
            for _ in 0..steps.unsigned_abs() {
                if let Some(b) = mouse::encode(sgr, button, MouseAction::Press, mods, cell) {
                    out.extend(b);
                }
            }
            if out.is_empty() {
                WheelOutcome::None
            } else {
                WheelOutcome::Report(out)
            }
        } else if mode.contains(TermMode::ALT_SCREEN) && mode.contains(TermMode::ALTERNATE_SCROLL) {
            let steps = self.steps.push(dy, line_height);
            let key = if steps > 0 { "up" } else { "down" };
            let app = mode.contains(TermMode::APP_CURSOR);
            let mut out = Vec::new();
            if let Some(bytes) = encode_key(key, None, KeyMods::default(), app) {
                for _ in 0..steps.unsigned_abs() {
                    out.extend_from_slice(&bytes);
                }
            }
            if out.is_empty() {
                WheelOutcome::None
            } else {
                WheelOutcome::Keys(out)
            }
        } else {
            let lines = self.pixel.apply(
                dy,
                line_height,
                model.display_offset(),
                model.history_size(),
            );
            if lines != 0 {
                model.scroll_lines(lines);
                WheelOutcome::Scrolled(lines)
            } else {
                WheelOutcome::None
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const LH: f32 = 20.0;

    #[test]
    fn fractional_deltas_accumulate_into_lines() {
        let mut s = PixelScroll::default();
        let mut off = 0usize;
        for _ in 0..3 {
            let d = s.apply(7.0, LH, off, 100);
            off = (off as i32 + d) as usize;
        }
        // 21px total: one line plus 1px of sub-line offset.
        assert_eq!(off, 1);
        assert!((s.frac - 1.0).abs() < 1e-3);
    }

    #[test]
    fn scrolls_back_down_both_directions() {
        let mut s = PixelScroll::default();
        let d = s.apply(45.0, LH, 0, 100);
        assert_eq!(d, 2);
        assert!((s.frac - 5.0).abs() < 1e-3);
        let d = s.apply(-10.0, LH, 2, 100);
        assert_eq!(d, -1);
        assert!((s.frac - 15.0).abs() < 1e-3);
    }

    #[test]
    fn clamps_at_bottom() {
        let mut s = PixelScroll::default();
        let d = s.apply(-500.0, LH, 3, 100);
        assert_eq!(d, -3);
        assert_eq!(s.frac, 0.0);
        assert_eq!(s.apply(-5.0, LH, 0, 100), 0);
        assert_eq!(s.frac, 0.0);
    }

    #[test]
    fn clamps_at_top_of_history() {
        let mut s = PixelScroll::default();
        let d = s.apply(10_000.0, LH, 0, 50);
        assert_eq!(d, 50);
        assert_eq!(s.frac, 0.0);
        assert_eq!(s.apply(15.0, LH, 50, 50), 0);
        assert_eq!(s.frac, 0.0);
    }

    #[test]
    fn empty_history_never_scrolls() {
        let mut s = PixelScroll::default();
        assert_eq!(s.apply(100.0, LH, 0, 0), 0);
        assert_eq!(s.frac, 0.0);
    }

    #[test]
    fn thumb_spans_the_track_from_oldest_to_live_screen() {
        let at = |offset| Thumb::new(300, 100, offset, 400.0, 28.0).expect("thumb");
        assert_eq!((at(0).height, at(0).top), (100.0, 300.0), "at the bottom");
        assert_eq!(at(300).top, 0.0, "at the oldest line");
        assert_eq!(at(150).top, 150.0);
        assert_eq!(at(0).offset_at(0.0), 300);
        assert_eq!(at(0).offset_at(150.0), 150);
        assert_eq!(at(0).offset_at(-50.0), 300, "dragged past the top");
        assert_eq!(at(0).offset_at(900.0), 0, "dragged past the bottom");
    }

    #[test]
    fn thumb_keeps_a_usable_height_and_needs_history() {
        let t = Thumb::new(20_000, 30, 0, 600.0, 28.0).expect("thumb");
        assert_eq!((t.height, t.top), (28.0, 572.0));
        assert_eq!(t.offset_at(0.0), 20_000);
        assert_eq!(Thumb::new(0, 30, 0, 600.0, 28.0), None);
        assert_eq!(Thumb::new(10, 30, 0, 0.0, 28.0), None);
        // A track shorter than the minimum: the thumb fills it and dragging does nothing.
        let t = Thumb::new(10, 1, 0, 20.0, 28.0).expect("thumb");
        assert_eq!((t.height, t.offset_at(5.0)), (20.0, 0));
    }

    #[test]
    fn step_accumulator_keeps_remainder() {
        let mut a = StepAccumulator::default();
        assert_eq!(a.push(7.0, 20.0), 0);
        assert_eq!(a.push(7.0, 20.0), 0);
        assert_eq!(a.push(7.0, 20.0), 1);
        assert_eq!(a.push(-45.0, 20.0), -2);
    }
}
