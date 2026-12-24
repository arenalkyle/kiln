//! Automated stand-ins for the manual scroll checks of the 1.1 spike (ADR-0003): they drive a
#![allow(clippy::unwrap_used)]
//! [`TermModel`] with fed bytes and the same [`WheelRouter`] the terminal view uses.
//!
//! Behaviour at the scrollback cap (documented here and in `MANUAL-CHECKS.md`): while history
//! grows, a scrolled-up viewport stays on the same content because `display_offset` grows with
//! it. Once history is full, the oldest lines are dropped as new ones arrive, so the content
//! under a scrolled-up viewport shifts; `display_offset` clamps at the history size and never
//! panics or exceeds it.

use super::mouse::{Cell, MouseMods};
use super::scroll::{PixelScroll, WheelOutcome, WheelRouter};
use super::{GridSize, TermModel};

const SIZE: GridSize = GridSize {
    cols: 80,
    lines: 24,
};
const LH: f32 = 20.0;
const CELL: Cell = Cell { col: 3, row: 4 };

fn model_with_lines(scrollback: usize, lines: usize) -> TermModel {
    let mut m = TermModel::new(SIZE, scrollback);
    feed_lines(&mut m, 0..lines);
    m
}

fn feed_lines(m: &mut TermModel, range: std::ops::Range<usize>) {
    for i in range {
        m.feed(format!("line {i}\r\n").as_bytes());
    }
}

#[test]
fn scrolled_up_top_line_is_stable_across_20k_streamed_lines() {
    let mut m = model_with_lines(50_000, 300);
    m.scroll_lines(100);
    let top = m.visible_top_line();
    assert!(top.starts_with("line "), "{top:?}");
    for chunk in 0..20 {
        feed_lines(&mut m, 300 + chunk * 1000..300 + (chunk + 1) * 1000);
        assert_eq!(
            m.visible_top_line(),
            top,
            "viewport moved after chunk {chunk}"
        );
    }
    assert!(m.history_size() > 20_000);
    m.scroll_to_bottom();
    assert!(m.screen_has_line("line 20299"));
}

/// At `assert_ne!(m.visible_top_line(), top_before);`: The oldest lines were dropped: what the
/// viewport shows is newer than before.
#[test]
fn at_the_cap_the_offset_clamps_without_panicking() {
    let cap = 500;
    let mut m = model_with_lines(cap, 600);
    assert_eq!(m.history_size(), cap);
    m.scroll_lines(10_000);
    assert_eq!(m.display_offset(), cap, "scrolled to the very top");
    let top_before = m.visible_top_line();
    for i in 600..5_600 {
        m.feed(format!("line {i}\r\n").as_bytes());
        assert!(m.display_offset() <= m.history_size());
        assert!(m.history_size() <= cap);
    }
    assert_eq!(m.history_size(), cap);
    assert_eq!(m.display_offset(), cap, "stays clamped at the oldest line");
    assert_ne!(m.visible_top_line(), top_before);
    m.scroll_lines(-10_000);
    assert_eq!(m.display_offset(), 0);
    assert!(m.screen_has_line("line 5599"));
}

/// At `feed_lines(&mut m, 400..1_200);`: History grows from ~376 to the cap: the viewport must not
/// move.
///
/// At `feed_lines(&mut m, 1_200..3_000);`: Past the cap the offset can no longer follow.
#[test]
fn below_the_cap_a_scrolled_viewport_tracks_growth_then_clamps() {
    let cap = 1_000;
    let mut m = model_with_lines(cap, 400);
    m.scroll_lines(50);
    let top = m.visible_top_line();
    feed_lines(&mut m, 400..1_200);
    assert_eq!(m.visible_top_line(), top);
    assert!(m.display_offset() > 50);
    feed_lines(&mut m, 1_200..3_000);
    assert!(m.display_offset() <= cap);
    assert_ne!(m.visible_top_line(), top);
}

/// Feeds `deltas` through a [`PixelScroll`] starting at `offset`; returns the offsets in
/// pixels after each event and the final line offset.
fn run_deltas(deltas: &[f32], mut offset: usize, history: usize) -> (Vec<f32>, usize) {
    let mut s = PixelScroll::default();
    let mut px = Vec::new();
    for d in deltas {
        let lines = s.apply(*d, LH, offset, history);
        offset = (offset as i32 + lines) as usize;
        px.push(offset as f32 * LH + s.frac);
    }
    (px, offset)
}

/// A trackpad-like gesture: ramp up, steady, momentum decay, all small fractional deltas.
fn trackpad_gesture(sign: f32) -> Vec<f32> {
    let mut v = Vec::new();
    v.extend((1..=10).map(|i| sign * 0.37 * i as f32));
    v.extend(std::iter::repeat_n(sign * 3.9, 40));
    let mut d = 3.9_f32;
    while d > 0.05 {
        d *= 0.9;
        v.push(sign * d);
    }
    v
}

/// At `let max_step = deltas.iter().cloned().fold(0.0, …`: Every individual step is small: smooth,
/// never a jump of more than the largest delta.
#[test]
fn trackpad_deltas_give_monotonic_offsets_and_exact_totals() {
    let deltas = trackpad_gesture(1.0);
    let total: f32 = deltas.iter().sum();
    let (px, offset) = run_deltas(&deltas, 0, 10_000);
    assert!(px.windows(2).all(|w| w[1] >= w[0] - 1e-3), "not monotonic");
    let max_step = deltas.iter().cloned().fold(0.0, f32::max);
    assert!(px.windows(2).all(|w| w[1] - w[0] <= max_step + 1e-2));
    let last = *px.last().unwrap_or(&0.0);
    assert!((last - total).abs() < 0.05, "px {last} vs total {total}");
    assert_eq!(offset, (total / LH).floor() as usize);
}

#[test]
fn many_tiny_deltas_lose_nothing() {
    let deltas = vec![0.013_f32; 30_000];
    let total: f32 = deltas.iter().sum();
    let (px, offset) = run_deltas(&deltas, 0, 10_000);
    assert!((px.last().unwrap() - total).abs() < 0.5);
    assert_eq!(offset, (total / LH).floor() as usize);
}

/// At `assert!(px[..up.len()].windows(2).all(|w| w[1] >= …`: Up then the mirrored down returns to
/// (almost) the start, monotonic on each leg.
#[test]
fn direction_reversal_retraces_the_same_pixels() {
    let up = trackpad_gesture(1.0);
    let down = trackpad_gesture(-1.0);
    let mut all = up.clone();
    all.extend(down);
    let (px, offset) = run_deltas(&all, 0, 10_000);
    let peak = px[up.len() - 1];
    assert!(peak > 100.0);
    assert!(px[..up.len()].windows(2).all(|w| w[1] >= w[0] - 1e-3));
    assert!(px[up.len() - 1..].windows(2).all(|w| w[1] <= w[0] + 1e-3));
    assert!(px.last().unwrap().abs() < 0.1, "ended at {:?}", px.last());
    assert_eq!(offset, 0);
}

/// At `let (px, offset) = run_deltas(&[500.0, -20.0], 0, …`: Overshoot the top, then reverse: the
/// offset must start falling at once.
#[test]
fn reversal_at_the_top_of_history_does_not_stick() {
    let (px, offset) = run_deltas(&[500.0, -20.0], 0, 10);
    assert_eq!(px[0], 10.0 * LH);
    assert_eq!(offset, 9);
    assert!((px[1] - 180.0).abs() < 1e-3);
}

fn router_after(m: &mut TermModel, r: &mut WheelRouter, dy: f32) -> WheelOutcome {
    r.route(m, dy, LH, MouseMods::default(), CELL)
}

#[test]
fn wheel_scrolls_scrollback_on_the_primary_screen() {
    let mut m = model_with_lines(1_000, 200);
    let mut r = WheelRouter::default();
    let out = router_after(&mut m, &mut r, 3.0 * LH);
    assert_eq!(out, WheelOutcome::Scrolled(3));
    assert_eq!(m.display_offset(), 3);
}

/// At `assert_eq!(m.history_size(), 0);`: The alternate screen has no scrollback of its own and the
/// wheel did not scroll it.
#[test]
fn alt_screen_with_mouse_mode_gets_sgr_reports_not_scrollback_moves() {
    let mut m = model_with_lines(1_000, 200);
    m.scroll_lines(40);
    let top = m.visible_top_line();
    let hist = m.history_size();
    m.feed(b"\x1b[?1049h\x1b[?1000h\x1b[?1006h");
    let mut r = WheelRouter::default();
    let out = router_after(&mut m, &mut r, 2.0 * LH);
    assert_eq!(
        out,
        WheelOutcome::Report(b"\x1b[<64;4;5M\x1b[<64;4;5M".to_vec())
    );
    let out = router_after(&mut m, &mut r, -LH);
    assert_eq!(out, WheelOutcome::Report(b"\x1b[<65;4;5M".to_vec()));
    assert_eq!(router_after(&mut m, &mut r, 7.0), WheelOutcome::None);
    assert_eq!(m.history_size(), 0);
    assert_eq!(m.display_offset(), 0);

    m.feed(b"\x1b[?1000l\x1b[?1006l\x1b[?1049l");
    assert_eq!(m.history_size(), hist);
    assert_eq!(m.display_offset(), 40);
    assert_eq!(m.visible_top_line(), top);
}

#[test]
fn shift_overrides_mouse_mode_and_scrolls_history() {
    let mut m = model_with_lines(1_000, 200);
    m.feed(b"\x1b[?1000h\x1b[?1006h");
    let mut r = WheelRouter::default();
    let mods = MouseMods {
        shift: true,
        ..MouseMods::default()
    };
    let out = r.route(&mut m, 2.0 * LH, LH, mods, CELL);
    assert_eq!(out, WheelOutcome::Scrolled(2));
}

#[test]
fn alt_screen_without_mouse_mode_sends_arrow_keys() {
    let mut m = model_with_lines(1_000, 50);
    m.feed(b"\x1b[?1049h");
    let mut r = WheelRouter::default();
    let out = router_after(&mut m, &mut r, 2.0 * LH);
    match out {
        WheelOutcome::Keys(b) => assert!(!b.is_empty() && b.starts_with(b"\x1b")),
        other => panic!("expected arrow keys, got {other:?}"),
    }
    assert_eq!(m.display_offset(), 0);
}
