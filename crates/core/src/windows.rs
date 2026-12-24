//! Windows: the main window plus detached ones, each a [`Layout`] tree of panes and tabs that
//! reference terminals by [`TerminalId`] only.
//!
//! Detaching, re-docking and moving a tab between windows are view moves: the terminal (pty,
//! scrollback, running program) is never touched. Invariant, checked by a property-style test:
//! every terminal added and not closed appears in exactly one window, pane and tab.
//!
//! Pure logic: no window, no pty. The app maps these windows to OS windows.

use crate::layout::{DropZone, Layout, PaneId, Rect, Tab};
use crate::terminal::TerminalId;

/// Handle for a window within one process. [`MAIN_WINDOW`] always exists.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct WindowId(pub u64);

/// The main window: closing it quits the app, so it is never detached or dropped.
pub const MAIN_WINDOW: WindowId = WindowId(0);

/// The first window of `front_to_back` whose screen rectangle holds `(x, y)`, with the point
/// relative to that window.
pub fn window_at(
    front_to_back: &[(WindowId, Rect)],
    x: f32,
    y: f32,
) -> Option<(WindowId, f32, f32)> {
    front_to_back.iter().find_map(|(id, r)| {
        let (lx, ly) = (x - r.x, y - r.y);
        (lx >= 0.0 && ly >= 0.0 && lx < r.w && ly < r.h).then_some((*id, lx, ly))
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct DetachedWindow {
    pub id: WindowId,
    pub layout: Layout,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Windows {
    main: Layout,
    detached: Vec<DetachedWindow>,
    focus: WindowId,
    next_window: u64,
}

impl Default for Windows {
    fn default() -> Self {
        Self::new()
    }
}

impl Windows {
    /// A main window with one empty pane.
    pub fn new() -> Self {
        Self::with_main(Layout::new())
    }

    pub fn with_main(main: Layout) -> Self {
        Self {
            main,
            detached: Vec::new(),
            focus: MAIN_WINDOW,
            next_window: 1,
        }
    }

    pub fn main(&self) -> &Layout {
        &self.main
    }

    /// Window IDs, the main window first, then detached windows in creation order.
    pub fn ids(&self) -> Vec<WindowId> {
        std::iter::once(MAIN_WINDOW)
            .chain(self.detached.iter().map(|w| w.id))
            .collect()
    }

    pub fn window_count(&self) -> usize {
        1 + self.detached.len()
    }

    pub fn detached(&self) -> &[DetachedWindow] {
        &self.detached
    }

    pub fn layout(&self, id: WindowId) -> Option<&Layout> {
        if id == MAIN_WINDOW {
            Some(&self.main)
        } else {
            self.detached.iter().find(|w| w.id == id).map(|w| &w.layout)
        }
    }

    pub fn layout_mut(&mut self, id: WindowId) -> Option<&mut Layout> {
        if id == MAIN_WINDOW {
            Some(&mut self.main)
        } else {
            self.detached
                .iter_mut()
                .find(|w| w.id == id)
                .map(|w| &mut w.layout)
        }
    }

    pub fn contains(&self, id: WindowId) -> bool {
        self.layout(id).is_some()
    }

    /// Every terminal in every window: main first, then pane and tab order.
    pub fn terminal_ids(&self) -> Vec<TerminalId> {
        let mut out = self.main.terminal_ids();
        for w in &self.detached {
            out.extend(w.layout.terminal_ids());
        }
        out
    }

    pub fn window_of(&self, terminal: TerminalId) -> Option<WindowId> {
        self.ids().into_iter().find(|id| {
            self.layout(*id)
                .is_some_and(|l| l.pane_of(terminal).is_some())
        })
    }

    pub fn pane_of(&self, terminal: TerminalId) -> Option<(WindowId, PaneId)> {
        let w = self.window_of(terminal)?;
        Some((w, self.layout(w)?.pane_of(terminal)?))
    }

    pub fn tab(&self, terminal: TerminalId) -> Option<&Tab> {
        self.layout(self.window_of(terminal)?)?.tab(terminal)
    }

    // ---- focus ----

    /// The window that last had focus (the main window if that one was closed).
    pub fn focused(&self) -> WindowId {
        if self.contains(self.focus) {
            self.focus
        } else {
            MAIN_WINDOW
        }
    }

    pub fn set_focused(&mut self, id: WindowId) -> bool {
        let ok = self.contains(id);
        if ok {
            self.focus = id;
        }
        ok
    }

    // ---- operations ----

    /// Adds a tab to `window`'s focused pane and makes it active.
    pub fn add_tab(&mut self, window: WindowId, tab: Tab) -> bool {
        let Some(l) = self.layout_mut(window) else {
            return false;
        };
        let pane = l.focus();
        l.add_tab(pane, tab)
    }

    /// Removes the tab for `terminal` (the caller closes the terminal itself). Drops a detached
    /// window that this empties. Returns whether the terminal was in a window.
    pub fn close_tab(&mut self, terminal: TerminalId) -> bool {
        let Some(w) = self.window_of(terminal) else {
            return false;
        };
        let closed = self.layout_mut(w).is_some_and(|l| l.close_tab(terminal));
        self.prune();
        closed
    }

    /// Closes a pane and its tabs (the caller closes the terminals); returns them. A detached
    /// window this empties is dropped.
    pub fn close_pane(&mut self, window: WindowId, pane: PaneId) -> Vec<TerminalId> {
        let ids = self
            .layout_mut(window)
            .map(|l| l.close_pane(pane))
            .unwrap_or_default();
        self.prune();
        ids
    }

    /// Moves a tab out of its window into a new detached window. Returns the new window, or
    /// `None` when the terminal is unknown or is already alone in a detached window.
    pub fn detach(&mut self, terminal: TerminalId) -> Option<WindowId> {
        let from = self.window_of(terminal)?;
        if from != MAIN_WINDOW && self.layout(from)?.terminal_ids().len() == 1 {
            return None;
        }
        let tab = self.tab(terminal)?.clone();
        self.layout_mut(from)?.close_tab(terminal);
        let id = WindowId(self.next_window);
        self.next_window += 1;
        let mut layout = Layout::new();
        let pane = layout.focus();
        layout.add_tab(pane, tab);
        self.detached.push(DetachedWindow { id, layout });
        self.focus = id;
        self.prune();
        Some(id)
    }

    /// Moves a tab from a detached window to the main window's focused pane.
    pub fn redock(&mut self, terminal: TerminalId) -> bool {
        match self.window_of(terminal) {
            Some(w) if w != MAIN_WINDOW => self.move_to_window(terminal, MAIN_WINDOW),
            _ => false,
        }
    }

    /// Moves a tab to `to`'s focused pane. A detached window this empties is dropped. False
    /// when the terminal or window is unknown or the tab is already in `to`.
    pub fn move_to_window(&mut self, terminal: TerminalId, to: WindowId) -> bool {
        let Some(from) = self.window_of(terminal) else {
            return false;
        };
        if from == to || !self.contains(to) {
            return false;
        }
        let Some(tab) = self.tab(terminal).cloned() else {
            return false;
        };
        if let Some(l) = self.layout_mut(from) {
            l.close_tab(terminal);
        }
        self.add_tab(to, tab);
        self.focus = to;
        self.prune();
        true
    }

    /// Moves a tab to where it was dropped: on `pane` of window `to`, in `zone` (see
    /// [`Layout::insert_tab`]). False when nothing would change: unknown terminal or pane, or a
    /// tab dropped on itself or on the pane it is alone in.
    pub fn drop_tab(
        &mut self,
        terminal: TerminalId,
        to: WindowId,
        pane: PaneId,
        zone: DropZone,
        before: Option<TerminalId>,
    ) -> bool {
        let (Some((from, source)), Some(tab)) =
            (self.pane_of(terminal), self.tab(terminal).cloned())
        else {
            return false;
        };
        let Some(target) = self.layout(to).and_then(|l| l.pane(pane)) else {
            return false;
        };
        if from == to && source == pane && (target.tabs.len() == 1 || before == Some(terminal)) {
            return false;
        }
        if let Some(l) = self.layout_mut(from) {
            l.close_tab(terminal);
        }
        let done = self
            .layout_mut(to)
            .is_some_and(|l| l.insert_tab(pane, tab, zone, before));
        self.focus = to;
        self.prune();
        done
    }

    /// Closes a detached window by moving all its tabs to the main window (terminals are never
    /// killed). Returns the re-docked terminals; empty for the main window or an unknown ID.
    pub fn close_window(&mut self, id: WindowId) -> Vec<TerminalId> {
        if id == MAIN_WINDOW || !self.contains(id) {
            return Vec::new();
        }
        let ids = self
            .layout(id)
            .map(Layout::terminal_ids)
            .unwrap_or_default();
        for t in &ids {
            self.move_to_window(*t, MAIN_WINDOW);
        }
        // A window without tabs (never expected) is still removed.
        self.detached.retain(|w| w.id != id);
        self.focus = MAIN_WINDOW;
        ids
    }

    /// Forgets every terminal and detached window; leaves one empty main pane.
    pub fn clear(&mut self) -> Vec<TerminalId> {
        let ids = self.terminal_ids();
        *self = Self {
            next_window: self.next_window,
            ..Self::new()
        };
        ids
    }

    fn prune(&mut self) {
        self.detached
            .retain(|w| !w.layout.terminal_ids().is_empty());
        if !self.contains(self.focus) {
            self.focus = MAIN_WINDOW;
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::layout::{Axis, TabSpec};

    fn tab(n: u64) -> Tab {
        Tab {
            terminal: TerminalId(n),
            spec: TabSpec {
                title: format!("t{n}"),
                ..TabSpec::default()
            },
        }
    }

    fn windows_with(n: u64) -> Windows {
        let mut w = Windows::new();
        for i in 1..=n {
            assert!(w.add_tab(MAIN_WINDOW, tab(i)));
        }
        w
    }

    #[test]
    fn a_detached_window_gets_its_own_file_pane() {
        let mut w = windows_with(2);
        let id = w.detach(TerminalId(2)).unwrap();
        let file = Tab {
            terminal: TerminalId(3),
            spec: TabSpec::file_tab("a.rs"),
        };
        assert!(w.layout_mut(id).unwrap().open_beside(file, Some(1000.0)));
        assert_eq!(w.layout(id).unwrap().pane_count(), 2);
        assert_eq!(w.main().pane_count(), 1);
        w.close_tab(TerminalId(3));
        assert_eq!(w.layout(id).unwrap().pane_count(), 1);
    }

    #[test]
    fn detach_moves_the_tab_into_a_new_window() {
        let mut w = windows_with(3);
        let id = w.detach(TerminalId(2)).unwrap();
        assert_eq!(w.window_count(), 2);
        assert_eq!(w.window_of(TerminalId(2)), Some(id));
        assert_eq!(w.main().terminal_ids(), vec![TerminalId(1), TerminalId(3)]);
        assert_eq!(w.focused(), id);
        // The spec travels with the tab.
        assert_eq!(w.tab(TerminalId(2)).unwrap().spec.title, "t2");
    }

    #[test]
    fn detach_from_a_split_pane_collapses_it() {
        let mut w = windows_with(1);
        let pane = w.main().focus();
        w.layout_mut(MAIN_WINDOW)
            .unwrap()
            .split(pane, Axis::Row, tab(2))
            .unwrap();
        assert_eq!(w.main().pane_count(), 2);
        w.detach(TerminalId(2)).unwrap();
        assert_eq!(w.main().pane_count(), 1);
    }

    #[test]
    fn detaching_the_only_tab_of_main_leaves_an_empty_main() {
        let mut w = windows_with(1);
        let id = w.detach(TerminalId(1)).unwrap();
        assert!(w.main().terminal_ids().is_empty());
        assert_eq!(w.window_of(TerminalId(1)), Some(id));
    }

    #[test]
    fn a_lone_tab_in_a_detached_window_cannot_detach_again() {
        let mut w = windows_with(2);
        let id = w.detach(TerminalId(1)).unwrap();
        assert_eq!(w.detach(TerminalId(1)), None);
        assert_eq!(w.window_count(), 2);
        assert_eq!(w.window_of(TerminalId(1)), Some(id));
    }

    #[test]
    fn detach_from_a_detached_window_with_several_tabs() {
        let mut w = windows_with(3);
        let a = w.detach(TerminalId(1)).unwrap();
        assert!(w.move_to_window(TerminalId(2), a));
        let b = w.detach(TerminalId(2)).unwrap();
        assert_ne!(a, b);
        assert_eq!(w.window_count(), 3);
        assert_eq!(w.window_of(TerminalId(1)), Some(a));
    }

    #[test]
    fn redock_returns_the_tab_to_the_main_focused_pane() {
        let mut w = windows_with(2);
        let id = w.detach(TerminalId(2)).unwrap();
        assert!(w.redock(TerminalId(2)));
        assert!(!w.contains(id), "emptied window is dropped");
        assert_eq!(w.window_of(TerminalId(2)), Some(MAIN_WINDOW));
        assert_eq!(w.focused(), MAIN_WINDOW);
        let main = w.main();
        let active = main.pane(main.focus()).unwrap().active_tab().unwrap();
        assert_eq!(active.terminal, TerminalId(2));
        assert!(!w.redock(TerminalId(2)), "already in main");
        assert!(!w.redock(TerminalId(99)));
    }

    #[test]
    fn move_between_detached_windows() {
        let mut w = windows_with(3);
        let a = w.detach(TerminalId(1)).unwrap();
        let b = w.detach(TerminalId(2)).unwrap();
        assert!(w.move_to_window(TerminalId(1), b));
        assert!(!w.contains(a));
        assert_eq!(w.window_of(TerminalId(1)), Some(b));
        assert_eq!(w.layout(b).unwrap().terminal_ids().len(), 2);
        assert!(!w.move_to_window(TerminalId(1), b), "same window");
        assert!(
            !w.move_to_window(TerminalId(1), WindowId(77)),
            "unknown window"
        );
    }

    #[test]
    fn closing_a_window_redocks_everything_and_never_drops_terminals() {
        let mut w = windows_with(3);
        let a = w.detach(TerminalId(1)).unwrap();
        w.move_to_window(TerminalId(2), a);
        let before: BTreeSet<_> = w.terminal_ids().into_iter().collect();
        let moved = w.close_window(a);
        assert_eq!(moved.len(), 2);
        assert_eq!(w.window_count(), 1);
        assert_eq!(w.main().terminal_ids().len(), 3);
        let after: BTreeSet<_> = w.terminal_ids().into_iter().collect();
        assert_eq!(before, after);
        assert!(w.close_window(MAIN_WINDOW).is_empty());
        assert_eq!(w.window_count(), 1);
    }

    #[test]
    fn closing_the_last_tab_of_a_detached_window_drops_the_window() {
        let mut w = windows_with(2);
        let a = w.detach(TerminalId(2)).unwrap();
        assert!(w.close_tab(TerminalId(2)));
        assert!(!w.contains(a));
        assert_eq!(w.focused(), MAIN_WINDOW);
        assert!(!w.close_tab(TerminalId(2)));
    }

    #[test]
    fn dropping_a_tab_splits_tabs_and_crosses_windows() {
        let mut w = windows_with(3);
        let main = w.main().focus();
        assert!(w.drop_tab(TerminalId(3), MAIN_WINDOW, main, DropZone::Right, None));
        let right = w.main().pane_of(TerminalId(3)).unwrap();
        assert!(w.drop_tab(TerminalId(2), MAIN_WINDOW, right, DropZone::Bottom, None));
        assert_eq!(w.main().pane_count(), 3, "a grid");
        // Back to the middle of the first pane: the emptied pane closes.
        assert!(w.drop_tab(TerminalId(2), MAIN_WINDOW, main, DropZone::Center, None));
        assert_eq!(w.main().pane_count(), 2);
        assert!(!w.drop_tab(TerminalId(3), MAIN_WINDOW, right, DropZone::Left, None));
        // Into another window and back.
        let out = w.detach(TerminalId(1)).unwrap();
        let pane = w.layout(out).unwrap().focus();
        assert!(w.drop_tab(TerminalId(2), out, pane, DropZone::Top, None));
        assert_eq!(w.layout(out).unwrap().pane_count(), 2);
        assert!(w.drop_tab(TerminalId(1), MAIN_WINDOW, right, DropZone::Center, None));
        assert!(w.drop_tab(TerminalId(2), MAIN_WINDOW, right, DropZone::Center, None));
        assert!(!w.contains(out), "emptied window is dropped");
    }

    #[test]
    fn window_at_takes_the_frontmost_window_under_the_point() {
        let rect = |x, y| Rect {
            x,
            y,
            w: 100.0,
            h: 100.0,
        };
        let list = [
            (WindowId(2), rect(50.0, 50.0)),
            (MAIN_WINDOW, rect(0.0, 0.0)),
        ];
        assert_eq!(
            window_at(&list, 60.0, 70.0),
            Some((WindowId(2), 10.0, 20.0))
        );
        assert_eq!(
            window_at(&list, 10.0, 20.0),
            Some((MAIN_WINDOW, 10.0, 20.0))
        );
        assert_eq!(window_at(&list, 200.0, 20.0), None);
    }

    #[test]
    fn focus_follows_windows() {
        let mut w = windows_with(2);
        let a = w.detach(TerminalId(2)).unwrap();
        assert!(w.set_focused(MAIN_WINDOW));
        assert_eq!(w.focused(), MAIN_WINDOW);
        assert!(w.set_focused(a));
        assert!(!w.set_focused(WindowId(42)));
        assert_eq!(w.focused(), a);
    }

    /// xorshift: a seeded generator so a failing sequence can be replayed.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n.max(1) as u64) as usize
        }
    }

    fn assert_invariant(w: &Windows, live: &BTreeSet<TerminalId>, ctx: &str) {
        let all = w.terminal_ids();
        let set: BTreeSet<_> = all.iter().copied().collect();
        assert_eq!(all.len(), set.len(), "duplicate terminal: {ctx}");
        assert_eq!(&set, live, "terminals lost or invented: {ctx}");
        for id in w.ids() {
            let l = w.layout(id).unwrap();
            if id != MAIN_WINDOW {
                assert!(!l.terminal_ids().is_empty(), "empty detached window: {ctx}");
            }
            assert!(l.pane(l.focus()).is_some(), "dangling pane focus: {ctx}");
            if let Some(m) = l.maximised() {
                assert_eq!(m, l.focus(), "a hidden pane has the focus: {ctx}");
                assert!(l.pane_count() > 1, "a single pane is maximised: {ctx}");
            }
        }
        assert!(w.contains(w.focused()), "dangling window focus: {ctx}");
        for t in live {
            let (win, pane) = w.pane_of(*t).unwrap();
            let n: usize = w
                .layout(win)
                .unwrap()
                .pane(pane)
                .unwrap()
                .tabs
                .iter()
                .filter(|x| x.terminal == *t)
                .count();
            assert_eq!(n, 1, "{t:?} not in exactly one tab: {ctx}");
        }
    }

    #[test]
    fn random_operations_keep_every_terminal_in_exactly_one_place() {
        for seed in 1..=60u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
            let mut w = Windows::new();
            let mut live = BTreeSet::new();
            let mut next = 1u64;
            for step in 0..300 {
                let ids: Vec<_> = live.iter().copied().collect();
                let pick = |rng: &mut Rng| ids.get(rng.below(ids.len())).copied();
                let wins = w.ids();
                let op = rng.below(14);
                let ctx = format!("seed {seed} step {step} op {op}");
                match op {
                    0 | 1 => {
                        let win = wins[rng.below(wins.len())];
                        assert!(w.add_tab(win, tab(next)));
                        live.insert(TerminalId(next));
                        next += 1;
                    }
                    2 => {
                        if let Some(t) = pick(&mut rng) {
                            w.detach(t);
                        }
                    }
                    3 => {
                        if let Some(t) = pick(&mut rng) {
                            w.redock(t);
                        }
                    }
                    4 | 5 => {
                        if let Some(t) = pick(&mut rng) {
                            let to = wins[rng.below(wins.len())];
                            w.move_to_window(t, to);
                        }
                    }
                    6 => {
                        let win = wins[rng.below(wins.len())];
                        w.close_window(win);
                    }
                    7 => {
                        if let Some(t) = pick(&mut rng) {
                            assert!(w.close_tab(t));
                            live.remove(&t);
                        }
                    }
                    8 => {
                        let win = wins[rng.below(wins.len())];
                        let pane = w.layout(win).map(|l| l.focus()).unwrap();
                        for t in w.close_pane(win, pane) {
                            assert!(live.remove(&t), "{ctx}");
                        }
                    }
                    9 => {
                        if let Some(t) = pick(&mut rng) {
                            let win = wins[rng.below(wins.len())];
                            let panes: Vec<_> = w
                                .layout(win)
                                .unwrap()
                                .panes()
                                .iter()
                                .map(|p| p.id)
                                .collect();
                            let pane = panes[rng.below(panes.len())];
                            let zone = [
                                DropZone::Center,
                                DropZone::Left,
                                DropZone::Right,
                                DropZone::Top,
                                DropZone::Bottom,
                            ][rng.below(5)];
                            let before = pick(&mut rng);
                            w.drop_tab(t, win, pane, zone, before);
                        }
                    }
                    10 => {
                        let win = wins[rng.below(wins.len())];
                        w.layout_mut(win).unwrap().toggle_maximised();
                    }
                    11 => {
                        let win = wins[rng.below(wins.len())];
                        w.layout_mut(win).unwrap().cycle_focus(1);
                    }
                    12 => {
                        if let Some(t) = pick(&mut rng) {
                            let (win, _) = w.pane_of(t).unwrap();
                            let l = w.layout_mut(win).unwrap();
                            let to = l.focus();
                            l.move_tab(t, to);
                        }
                    }
                    _ => {
                        let win = wins[rng.below(wins.len())];
                        w.set_focused(win);
                        if let Some(l) = w.layout_mut(win) {
                            let pane = l.focus();
                            let axis = if rng.below(2) == 0 {
                                Axis::Row
                            } else {
                                Axis::Column
                            };
                            l.split(pane, axis, tab(next));
                            live.insert(TerminalId(next));
                            next += 1;
                        }
                    }
                }
                assert_invariant(&w, &live, &ctx);
            }
        }
    }
}
