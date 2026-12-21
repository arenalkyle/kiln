//! Terminal layout: a tree of splits whose leaves are panes, each pane holding tabs.
//!
//! The model references terminals by [`TerminalId`] only and never owns a pty, so moving a tab
//! to another pane or window is a view change. Saved layouts keep each tab's spawn spec (not
//! live state); loading one spawns fresh shells. Pure logic: no window, no pty.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::terminal::TerminalId;

pub const MIN_RATIO: f32 = 0.1;
pub const MAX_RATIO: f32 = 0.9;
/// Current layout file format version.
pub const LAYOUT_VERSION: u32 = 4;
/// Oldest layout file version this build still reads (version 1 has no detached windows, version
/// 2 no document tabs, version 3 no diff tabs).
pub const MIN_LAYOUT_VERSION: u32 = 1;
/// Name of the layout restored on start and rewritten on every change.
pub const LAST_LAYOUT: &str = "last";

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct PaneId(pub u64);

/// How a split lays out its two children.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    /// Side by side (a "split right").
    Row,
    /// Stacked (a "split down").
    Column,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// How to start a tab's terminal. `program: None` is the system shell.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TabSpec {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
    /// A document tab (version 3): the file the viewer shows. Such a tab has no terminal; the
    /// other fields are unused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc: Option<PathBuf>,
    /// A diff tab (version 4): one file's diff in a Session or a whole Ticket. Such a tab has
    /// no terminal either.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<DiffTarget>,
}

/// What a diff tab shows: a file in one Session's diff or in a Ticket's whole diff.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DiffTarget {
    /// The Session ID (a Session diff).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The Ticket ID (a whole-Ticket diff, when no Session is named).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket: Option<String>,
    /// The repository root, when the Ticket worked in several.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    /// The file's path in the repository.
    pub file: String,
}

impl DiffTarget {
    pub fn session(session: impl Into<String>, file: impl Into<String>) -> Self {
        Self {
            session: Some(session.into()),
            file: file.into(),
            ..Self::default()
        }
    }

    pub fn ticket(
        ticket: impl Into<String>,
        repo: Option<String>,
        file: impl Into<String>,
    ) -> Self {
        Self {
            ticket: Some(ticket.into()),
            repo,
            file: file.into(),
            ..Self::default()
        }
    }

    /// Tab title: `<file name> (<session short id>|<ticket>)`.
    pub fn title(&self) -> String {
        let name = self.file.rsplit('/').next().unwrap_or(&self.file);
        match (&self.session, &self.ticket) {
            (Some(s), _) => format!("{name} ({})", crate::session::short_id(s)),
            (None, Some(t)) => format!("{name} ({t})"),
            _ => name.to_owned(),
        }
    }
}

impl TabSpec {
    /// A diff tab for `target`.
    pub fn diff_tab(target: DiffTarget) -> Self {
        Self {
            title: target.title(),
            diff: Some(target),
            ..Self::default()
        }
    }
}

impl TabSpec {
    /// A document tab for `path`, titled with the file's name.
    pub fn document(path: impl Into<PathBuf>, title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            doc: Some(path.into()),
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tab {
    pub terminal: TerminalId,
    pub spec: TabSpec,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pane {
    pub id: PaneId,
    pub tabs: Vec<Tab>,
    pub active: usize,
}

impl Pane {
    pub fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Split {
    pub axis: Axis,
    /// Share of the space given to `first`, within [`MIN_RATIO`], [`MAX_RATIO`].
    pub ratio: f32,
    pub first: Box<Node>,
    pub second: Box<Node>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Pane(Pane),
    Split(Split),
}

/// A rectangle in the unit square.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub fn clamp_ratio(r: f32) -> f32 {
    if r.is_nan() {
        0.5
    } else {
        r.clamp(MIN_RATIO, MAX_RATIO)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    root: Node,
    focus: PaneId,
    next_pane: u64,
}

impl Default for Layout {
    fn default() -> Self {
        Self::new()
    }
}

fn empty_pane(id: PaneId) -> Pane {
    Pane {
        id,
        tabs: Vec::new(),
        active: 0,
    }
}

impl Layout {
    /// One empty pane.
    pub fn new() -> Self {
        Self {
            root: Node::Pane(empty_pane(PaneId(1))),
            focus: PaneId(1),
            next_pane: 2,
        }
    }

    pub fn root(&self) -> &Node {
        &self.root
    }

    pub fn focus(&self) -> PaneId {
        self.focus
    }

    /// Focus `pane` if it exists.
    pub fn set_focus(&mut self, pane: PaneId) -> bool {
        let ok = self.pane(pane).is_some();
        if ok {
            self.focus = pane;
        }
        ok
    }

    /// Panes in depth-first (reading) order.
    pub fn panes(&self) -> Vec<&Pane> {
        fn walk<'a>(n: &'a Node, out: &mut Vec<&'a Pane>) {
            match n {
                Node::Pane(p) => out.push(p),
                Node::Split(s) => {
                    walk(&s.first, out);
                    walk(&s.second, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.root, &mut out);
        out
    }

    pub fn pane_count(&self) -> usize {
        self.panes().len()
    }

    pub fn pane(&self, id: PaneId) -> Option<&Pane> {
        self.panes().into_iter().find(|p| p.id == id)
    }

    fn pane_mut(&mut self, id: PaneId) -> Option<&mut Pane> {
        fn walk(n: &mut Node, id: PaneId) -> Option<&mut Pane> {
            match n {
                Node::Pane(p) => (p.id == id).then_some(p),
                Node::Split(s) => walk(&mut s.first, id).or_else(|| walk(&mut s.second, id)),
            }
        }
        walk(&mut self.root, id)
    }

    /// All terminals referenced by the layout, in pane then tab order.
    pub fn terminal_ids(&self) -> Vec<TerminalId> {
        self.panes()
            .iter()
            .flat_map(|p| p.tabs.iter().map(|t| t.terminal))
            .collect()
    }

    pub fn pane_of(&self, terminal: TerminalId) -> Option<PaneId> {
        self.panes()
            .into_iter()
            .find(|p| p.tabs.iter().any(|t| t.terminal == terminal))
            .map(|p| p.id)
    }

    pub fn tab(&self, terminal: TerminalId) -> Option<&Tab> {
        self.panes()
            .into_iter()
            .flat_map(|p| p.tabs.iter())
            .find(|t| t.terminal == terminal)
    }

    /// Adds a tab to `pane` and makes it active.
    pub fn add_tab(&mut self, pane: PaneId, tab: Tab) -> bool {
        let Some(p) = self.pane_mut(pane) else {
            return false;
        };
        p.tabs.push(tab);
        p.active = p.tabs.len() - 1;
        true
    }

    /// Splits `pane` into itself plus a new pane holding `tab`; the new pane is second (right
    /// or below) and gets focus. Returns its ID.
    pub fn split(&mut self, pane: PaneId, axis: Axis, tab: Tab) -> Option<PaneId> {
        let new_id = PaneId(self.next_pane);
        let new_pane = Pane {
            id: new_id,
            tabs: vec![tab],
            active: 0,
        };
        fn walk(n: &mut Node, target: PaneId, axis: Axis, new_pane: &Pane) -> bool {
            match n {
                Node::Pane(p) if p.id == target => {
                    let old = std::mem::replace(p, empty_pane(PaneId(0)));
                    *n = Node::Split(Split {
                        axis,
                        ratio: 0.5,
                        first: Box::new(Node::Pane(old)),
                        second: Box::new(Node::Pane(new_pane.clone())),
                    });
                    true
                }
                Node::Pane(_) => false,
                Node::Split(s) => {
                    walk(&mut s.first, target, axis, new_pane)
                        || walk(&mut s.second, target, axis, new_pane)
                }
            }
        }
        if !walk(&mut self.root, pane, axis, &new_pane) {
            return None;
        }
        self.next_pane += 1;
        self.focus = new_id;
        Some(new_id)
    }

    /// Removes the tab for `terminal`. An emptied pane is closed (its sibling takes the space)
    /// unless it is the last pane. Returns whether the terminal was in the layout.
    pub fn close_tab(&mut self, terminal: TerminalId) -> bool {
        let Some(pane_id) = self.pane_of(terminal) else {
            return false;
        };
        let emptied = {
            let Some(p) = self.pane_mut(pane_id) else {
                return false;
            };
            if let Some(idx) = p.tabs.iter().position(|t| t.terminal == terminal) {
                p.tabs.remove(idx);
                if p.active > idx {
                    p.active -= 1;
                }
                p.active = p.active.min(p.tabs.len().saturating_sub(1));
            }
            p.tabs.is_empty()
        };
        if emptied && self.pane_count() > 1 {
            self.remove_pane(pane_id);
        }
        true
    }

    /// Closes a pane and every tab in it; returns the terminals that were in it. The last
    /// pane is emptied instead of removed.
    pub fn close_pane(&mut self, pane: PaneId) -> Vec<TerminalId> {
        let Some(p) = self.pane(pane) else {
            return Vec::new();
        };
        let ids: Vec<_> = p.tabs.iter().map(|t| t.terminal).collect();
        if self.pane_count() > 1 {
            self.remove_pane(pane);
        } else if let Some(p) = self.pane_mut(pane) {
            p.tabs.clear();
            p.active = 0;
        }
        ids
    }

    fn remove_pane(&mut self, id: PaneId) {
        fn without(node: Node, id: PaneId) -> Option<Node> {
            match node {
                Node::Pane(p) => (p.id != id).then_some(Node::Pane(p)),
                Node::Split(s) => {
                    let (axis, ratio) = (s.axis, s.ratio);
                    match (without(*s.first, id), without(*s.second, id)) {
                        (Some(a), Some(b)) => Some(Node::Split(Split {
                            axis,
                            ratio,
                            first: Box::new(a),
                            second: Box::new(b),
                        })),
                        (Some(x), None) | (None, Some(x)) => Some(x),
                        (None, None) => None,
                    }
                }
            }
        }
        let order: Vec<PaneId> = self.panes().iter().map(|p| p.id).collect();
        let root = std::mem::replace(&mut self.root, Node::Pane(empty_pane(PaneId(0))));
        self.root = without(root, id).unwrap_or_else(|| Node::Pane(empty_pane(PaneId(1))));
        if self.focus == id {
            let idx = order.iter().position(|p| *p == id).unwrap_or(0);
            let remaining: Vec<PaneId> = self.panes().iter().map(|p| p.id).collect();
            self.focus = remaining
                .get(idx.saturating_sub(1))
                .or(remaining.first())
                .copied()
                .unwrap_or(PaneId(1));
        }
    }

    /// Makes tab `index` of `pane` active.
    pub fn select_tab(&mut self, pane: PaneId, index: usize) -> bool {
        match self.pane_mut(pane) {
            Some(p) if index < p.tabs.len() => {
                p.active = index;
                true
            }
            _ => false,
        }
    }

    /// Activates the tab for `terminal` and focuses its pane.
    pub fn activate(&mut self, terminal: TerminalId) -> bool {
        let Some(pane) = self.pane_of(terminal) else {
            return false;
        };
        let idx = self
            .pane(pane)
            .and_then(|p| p.tabs.iter().position(|t| t.terminal == terminal))
            .unwrap_or(0);
        self.focus = pane;
        self.select_tab(pane, idx)
    }

    /// Moves the focused pane's active tab by `delta` (wrapping).
    pub fn cycle_tab(&mut self, delta: i32) {
        let focus = self.focus;
        if let Some(p) = self.pane_mut(focus) {
            let n = p.tabs.len() as i32;
            if n > 1 {
                p.active = (p.active as i32 + delta).rem_euclid(n) as usize;
            }
        }
    }

    /// Moves focus to the next/previous pane in reading order (wrapping).
    pub fn cycle_focus(&mut self, delta: i32) {
        let ids: Vec<PaneId> = self.panes().iter().map(|p| p.id).collect();
        if let Some(i) = ids.iter().position(|p| *p == self.focus) {
            let n = ids.len() as i32;
            self.focus = ids[(i as i32 + delta).rem_euclid(n) as usize];
        }
    }

    /// Moves a tab to another pane (view move; the terminal is untouched). An emptied source
    /// pane is closed.
    pub fn move_tab(&mut self, terminal: TerminalId, to: PaneId) -> bool {
        if self.pane(to).is_none() {
            return false;
        }
        let Some(tab) = self.tab(terminal).cloned() else {
            return false;
        };
        if self.pane_of(terminal) == Some(to) {
            return true;
        }
        // Add first so `to` survives the source pane collapsing.
        self.add_tab(to, tab);
        self.close_tab_only(terminal, to);
        self.focus = to;
        true
    }

    fn close_tab_only(&mut self, terminal: TerminalId, keep_in: PaneId) {
        let Some(from) = self
            .panes()
            .into_iter()
            .find(|p| p.id != keep_in && p.tabs.iter().any(|t| t.terminal == terminal))
            .map(|p| p.id)
        else {
            return;
        };
        if let Some(p) = self.pane_mut(from) {
            if let Some(idx) = p.tabs.iter().position(|t| t.terminal == terminal) {
                p.tabs.remove(idx);
                p.active = p.active.min(p.tabs.len().saturating_sub(1));
            }
            if p.tabs.is_empty() {
                self.remove_pane(from);
            }
        }
    }

    /// Sets the ratio of the split at `path` (`false` = first child, `true` = second child;
    /// empty = the root). The ratio is clamped. Returns false if `path` is not a split.
    pub fn set_ratio(&mut self, path: &[bool], ratio: f32) -> bool {
        let mut node = &mut self.root;
        for second in path {
            match node {
                Node::Split(s) => node = if *second { &mut s.second } else { &mut s.first },
                Node::Pane(_) => return false,
            }
        }
        match node {
            Node::Split(s) => {
                s.ratio = clamp_ratio(ratio);
                true
            }
            Node::Pane(_) => false,
        }
    }

    /// Where each pane sits in the unit square.
    pub fn rects(&self) -> Vec<(PaneId, Rect)> {
        fn walk(n: &Node, r: Rect, out: &mut Vec<(PaneId, Rect)>) {
            match n {
                Node::Pane(p) => out.push((p.id, r)),
                Node::Split(s) => {
                    let k = clamp_ratio(s.ratio);
                    let (a, b) = match s.axis {
                        Axis::Row => (
                            Rect { w: r.w * k, ..r },
                            Rect {
                                x: r.x + r.w * k,
                                w: r.w * (1.0 - k),
                                ..r
                            },
                        ),
                        Axis::Column => (
                            Rect { h: r.h * k, ..r },
                            Rect {
                                y: r.y + r.h * k,
                                h: r.h * (1.0 - k),
                                ..r
                            },
                        ),
                    };
                    walk(&s.first, a, out);
                    walk(&s.second, b, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(
            &self.root,
            Rect {
                x: 0.0,
                y: 0.0,
                w: 1.0,
                h: 1.0,
            },
            &mut out,
        );
        out
    }

    /// Moves focus to the nearest pane in `dir`. Returns whether focus moved.
    pub fn move_focus(&mut self, dir: Direction) -> bool {
        const EPS: f32 = 1e-4;
        let rects = self.rects();
        let Some(cur) = rects.iter().find(|(id, _)| *id == self.focus).map(|r| r.1) else {
            return false;
        };
        let overlap = |a0: f32, a1: f32, b0: f32, b1: f32| a1.min(b1) - a0.max(b0);
        let mut best: Option<(PaneId, f32, f32)> = None;
        for (id, r) in &rects {
            if *id == self.focus {
                continue;
            }
            let (gap, ov, off) = match dir {
                Direction::Right => (
                    r.x - (cur.x + cur.w),
                    overlap(cur.y, cur.y + cur.h, r.y, r.y + r.h),
                    ((r.y + r.h / 2.0) - (cur.y + cur.h / 2.0)).abs(),
                ),
                Direction::Left => (
                    cur.x - (r.x + r.w),
                    overlap(cur.y, cur.y + cur.h, r.y, r.y + r.h),
                    ((r.y + r.h / 2.0) - (cur.y + cur.h / 2.0)).abs(),
                ),
                Direction::Down => (
                    r.y - (cur.y + cur.h),
                    overlap(cur.x, cur.x + cur.w, r.x, r.x + r.w),
                    ((r.x + r.w / 2.0) - (cur.x + cur.w / 2.0)).abs(),
                ),
                Direction::Up => (
                    cur.y - (r.y + r.h),
                    overlap(cur.x, cur.x + cur.w, r.x, r.x + r.w),
                    ((r.x + r.w / 2.0) - (cur.x + cur.w / 2.0)).abs(),
                ),
            };
            if gap < -EPS || ov <= EPS {
                continue;
            }
            let better = best.is_none_or(|(_, g, o)| (gap, off) < (g, o));
            if better {
                best = Some((*id, gap, off));
            }
        }
        match best {
            Some((id, _, _)) => {
                self.focus = id;
                true
            }
            None => false,
        }
    }

    // ---- saved form ----

    pub fn to_saved(&self) -> SavedLayout {
        let (root, focus) = self.saved_tree();
        SavedLayout {
            version: LAYOUT_VERSION,
            root,
            focus,
            windows: Vec::new(),
        }
    }

    /// The saved tree and the reading-order index of the focused pane.
    pub fn saved_tree(&self) -> (SavedNode, usize) {
        fn walk(n: &Node) -> SavedNode {
            match n {
                Node::Pane(p) => SavedNode::Pane {
                    tabs: p.tabs.iter().map(|t| t.spec.clone()).collect(),
                    active: p.active,
                },
                Node::Split(s) => SavedNode::Split {
                    axis: s.axis,
                    ratio: s.ratio,
                    first: Box::new(walk(&s.first)),
                    second: Box::new(walk(&s.second)),
                },
            }
        }
        let focus = self
            .panes()
            .iter()
            .position(|p| p.id == self.focus)
            .unwrap_or(0);
        (walk(&self.root), focus)
    }

    /// Builds a live layout from a saved one, calling `spawn` once per saved tab (in reading
    /// order). Tabs whose spawn returns `None` are dropped, and panes left empty are removed.
    pub fn instantiate(
        saved: &SavedLayout,
        spawn: impl FnMut(&TabSpec) -> Option<TerminalId>,
    ) -> Self {
        Self::instantiate_tree(&saved.root, saved.focus, spawn)
    }

    /// Like [`Layout::instantiate`] for one window's tree.
    pub fn instantiate_tree(
        root: &SavedNode,
        focus_index: usize,
        mut spawn: impl FnMut(&TabSpec) -> Option<TerminalId>,
    ) -> Self {
        struct Ctx<'a> {
            next: u64,
            index: usize,
            focus_index: usize,
            focus: Option<PaneId>,
            spawn: &'a mut dyn FnMut(&TabSpec) -> Option<TerminalId>,
        }
        fn build(n: &SavedNode, c: &mut Ctx<'_>) -> Option<Node> {
            match n {
                SavedNode::Pane { tabs, active } => {
                    let idx = c.index;
                    c.index += 1;
                    let tabs: Vec<Tab> = tabs
                        .iter()
                        .filter_map(|spec| {
                            (c.spawn)(spec).map(|terminal| Tab {
                                terminal,
                                spec: spec.clone(),
                            })
                        })
                        .collect();
                    if tabs.is_empty() {
                        return None;
                    }
                    let id = PaneId(c.next);
                    c.next += 1;
                    if idx == c.focus_index {
                        c.focus = Some(id);
                    }
                    let active = (*active).min(tabs.len() - 1);
                    Some(Node::Pane(Pane { id, tabs, active }))
                }
                SavedNode::Split {
                    axis,
                    ratio,
                    first,
                    second,
                } => match (build(first, c), build(second, c)) {
                    (Some(a), Some(b)) => Some(Node::Split(Split {
                        axis: *axis,
                        ratio: clamp_ratio(*ratio),
                        first: Box::new(a),
                        second: Box::new(b),
                    })),
                    (Some(x), None) | (None, Some(x)) => Some(x),
                    (None, None) => None,
                },
            }
        }
        let mut c = Ctx {
            next: 1,
            index: 0,
            focus_index,
            focus: None,
            spawn: &mut spawn,
        };
        let root = build(root, &mut c);
        let (next, focus) = (c.next, c.focus);
        match root {
            Some(root) => {
                let mut layout = Self {
                    root,
                    focus: PaneId(1),
                    next_pane: next,
                };
                layout.focus = focus
                    .or_else(|| layout.panes().first().map(|p| p.id))
                    .unwrap_or(PaneId(1));
                layout
            }
            None => Self::new(),
        }
    }
}

// ---- saved layout file ----

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum SavedNode {
    Pane {
        tabs: Vec<TabSpec>,
        #[serde(default)]
        active: usize,
    },
    Split {
        axis: Axis,
        ratio: f32,
        first: Box<SavedNode>,
        second: Box<SavedNode>,
    },
}

/// The layout file (`<data>/layouts/<name>.json`): see `docs/FORMATS.md`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedLayout {
    pub version: u32,
    pub root: SavedNode,
    /// Index of the focused pane in reading order.
    #[serde(default)]
    pub focus: usize,
    /// Detached windows (version 2); absent in version 1 files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<SavedWindow>,
}

/// A detached window: its own pane tree plus where it sat on screen, when known.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedWindow {
    pub root: SavedNode,
    #[serde(default)]
    pub focus: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<WindowRect>,
}

/// Window position and size in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl SavedLayout {
    /// Tab specs in the order [`crate::windows::Windows::instantiate`] spawns them: the main
    /// window first, then each detached window.
    pub fn spawn_specs(&self) -> Vec<&TabSpec> {
        fn walk<'a>(n: &'a SavedNode, out: &mut Vec<&'a TabSpec>) {
            match n {
                SavedNode::Pane { tabs, .. } => out.extend(tabs.iter()),
                SavedNode::Split { first, second, .. } => {
                    walk(first, out);
                    walk(second, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.root, &mut out);
        for w in &self.windows {
            walk(&w.root, &mut out);
        }
        out
    }

    /// Number of windows: the main one plus the detached ones.
    pub fn window_count(&self) -> usize {
        1 + self.windows.len()
    }

    /// Panes in the main window.
    pub fn pane_count(&self) -> usize {
        fn count(n: &SavedNode) -> usize {
            match n {
                SavedNode::Pane { .. } => 1,
                SavedNode::Split { first, second, .. } => count(first) + count(second),
            }
        }
        count(&self.root)
    }

    pub fn to_json(&self) -> Result<String> {
        serde_json::to_string_pretty(self).map_err(|e| Error::Serialize {
            what: "layout",
            message: e.to_string(),
        })
    }

    /// Parses and sanitises a layout (ratios clamped). Unknown versions are rejected.
    pub fn from_json(text: &str) -> std::result::Result<Self, String> {
        let mut saved: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if !(MIN_LAYOUT_VERSION..=LAYOUT_VERSION).contains(&saved.version) {
            return Err(format!(
                "unsupported layout version {} (this build supports {MIN_LAYOUT_VERSION} to {LAYOUT_VERSION})",
                saved.version
            ));
        }
        // Older files read as the current version, so the next save upgrades them.
        saved.version = LAYOUT_VERSION;
        fn fix(n: &mut SavedNode) {
            match n {
                SavedNode::Pane { tabs, active } => {
                    *active = (*active).min(tabs.len().saturating_sub(1));
                }
                SavedNode::Split {
                    ratio,
                    first,
                    second,
                    ..
                } => {
                    *ratio = clamp_ratio(*ratio);
                    fix(first);
                    fix(second);
                }
            }
        }
        fix(&mut saved.root);
        for w in &mut saved.windows {
            fix(&mut w.root);
        }
        Ok(saved)
    }
}

/// Whether `name` is usable as a layout name (and so as a file name).
pub fn valid_layout_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ' '))
        && name.trim() == name
}

/// Layout files in local app data.
#[derive(Clone, Debug)]
pub struct LayoutStore {
    dir: PathBuf,
}

impl LayoutStore {
    pub fn new(dirs: &Dirs) -> Self {
        Self {
            dir: dirs.layouts_dir(),
        }
    }

    fn file(&self, name: &str) -> Result<PathBuf> {
        if !valid_layout_name(name) {
            return Err(Error::InvalidLayoutName(name.to_string()));
        }
        Ok(self.dir.join(format!("{name}.json")))
    }

    pub fn save(&self, name: &str, layout: &SavedLayout) -> Result<()> {
        let path = self.file(name)?;
        let text = layout.to_json()?;
        fs::create_dir_all(&self.dir).map_err(|e| Error::io("create", &self.dir, e))?;
        // Write a sibling temp file, then rename, so a crash never leaves a torn layout.
        let tmp = self.dir.join(format!(".{name}.json.tmp"));
        let write = || -> std::io::Result<()> {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(text.as_bytes())?;
            f.sync_all()
        };
        write().map_err(|e| Error::io("write", &tmp, e))?;
        fs::rename(&tmp, &path).map_err(|e| Error::io("rename", &path, e))
    }

    /// `Ok(None)` when no layout has that name.
    pub fn load(&self, name: &str) -> Result<Option<SavedLayout>> {
        let path = self.file(name)?;
        let text = match fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(Error::io("read", &path, e)),
        };
        SavedLayout::from_json(&text)
            .map(Some)
            .map_err(|message| Error::Parse { path, message })
    }

    /// Saved layout names, sorted, excluding the automatic `last` layout.
    pub fn list(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                (p.extension().and_then(|x| x.to_str()) == Some("json"))
                    .then(|| p.file_stem().and_then(|s| s.to_str()).map(str::to_string))
                    .flatten()
            })
            .filter(|n| valid_layout_name(n) && n != LAST_LAYOUT)
            .collect();
        names.sort();
        names
    }

    pub fn delete(&self, name: &str) -> Result<bool> {
        let path = self.file(name)?;
        match fs::remove_file(&path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(Error::io("delete", &path, e)),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn tab(n: u64) -> Tab {
        Tab {
            terminal: TerminalId(n),
            spec: TabSpec {
                title: format!("t{n}"),
                ..TabSpec::default()
            },
        }
    }

    fn two_panes() -> (Layout, PaneId, PaneId) {
        let mut l = Layout::new();
        let a = l.focus();
        l.add_tab(a, tab(1));
        let b = l.split(a, Axis::Row, tab(2)).unwrap();
        (l, a, b)
    }

    #[test]
    fn new_layout_has_one_empty_pane() {
        let l = Layout::new();
        assert_eq!(l.pane_count(), 1);
        assert!(l.terminal_ids().is_empty());
    }

    #[test]
    fn split_adds_pane_and_focuses_it() {
        let (l, a, b) = two_panes();
        assert_eq!(l.pane_count(), 2);
        assert_eq!(l.focus(), b);
        assert_eq!(l.terminal_ids(), vec![TerminalId(1), TerminalId(2)]);
        let rects = l.rects();
        assert_eq!(rects[0].0, a);
        assert!((rects[0].1.w - 0.5).abs() < 1e-6 && (rects[1].1.x - 0.5).abs() < 1e-6);
    }

    #[test]
    fn nested_splits_and_rects() {
        let (mut l, _, b) = two_panes();
        let c = l.split(b, Axis::Column, tab(3)).unwrap();
        assert_eq!(l.pane_count(), 3);
        let r = l.rects();
        let rc = r.iter().find(|(id, _)| *id == c).unwrap().1;
        assert!((rc.x - 0.5).abs() < 1e-6 && (rc.y - 0.5).abs() < 1e-6);
        assert!((rc.w - 0.5).abs() < 1e-6 && (rc.h - 0.5).abs() < 1e-6);
    }

    #[test]
    fn closing_last_tab_collapses_the_pane() {
        let (mut l, a, b) = two_panes();
        assert!(l.close_tab(TerminalId(2)));
        assert_eq!(l.pane_count(), 1);
        assert!(l.pane(b).is_none());
        assert_eq!(l.focus(), a);
        assert!(
            matches!(l.root(), Node::Pane(_)),
            "split collapsed to a pane"
        );
    }

    #[test]
    fn closing_the_only_tab_keeps_an_empty_pane() {
        let mut l = Layout::new();
        let a = l.focus();
        l.add_tab(a, tab(1));
        assert!(l.close_tab(TerminalId(1)));
        assert_eq!(l.pane_count(), 1);
        assert!(l.terminal_ids().is_empty());
        assert!(!l.close_tab(TerminalId(1)));
    }

    #[test]
    fn close_tab_keeps_a_valid_active_index() {
        let mut l = Layout::new();
        let a = l.focus();
        for n in 1..=3 {
            l.add_tab(a, tab(n));
        }
        assert_eq!(l.pane(a).unwrap().active, 2);
        l.close_tab(TerminalId(3));
        assert_eq!(l.pane(a).unwrap().active, 1);
        l.select_tab(a, 0);
        l.close_tab(TerminalId(1));
        assert_eq!(
            l.pane(a).unwrap().active_tab().unwrap().terminal,
            TerminalId(2)
        );
    }

    #[test]
    fn close_pane_returns_its_terminals() {
        let (mut l, a, b) = two_panes();
        l.add_tab(b, tab(3));
        assert_eq!(l.close_pane(b), vec![TerminalId(2), TerminalId(3)]);
        assert_eq!(l.pane_count(), 1);
        assert_eq!(l.close_pane(a), vec![TerminalId(1)]);
        assert_eq!(l.pane_count(), 1, "last pane is emptied, not removed");
        assert!(l.terminal_ids().is_empty());
    }

    #[test]
    fn ratios_clamp() {
        let (mut l, _, _) = two_panes();
        assert!(l.set_ratio(&[], 0.0));
        let Node::Split(s) = l.root() else { panic!() };
        assert_eq!(s.ratio, MIN_RATIO);
        assert!(l.set_ratio(&[], 5.0));
        let Node::Split(s) = l.root() else { panic!() };
        assert_eq!(s.ratio, MAX_RATIO);
        assert!(l.set_ratio(&[], f32::NAN));
        let Node::Split(s) = l.root() else { panic!() };
        assert_eq!(s.ratio, 0.5);
        assert!(!l.set_ratio(&[true], 0.3), "a pane has no ratio");
    }

    #[test]
    fn nested_ratio_by_path() {
        let (mut l, _, b) = two_panes();
        l.split(b, Axis::Column, tab(3)).unwrap();
        assert!(l.set_ratio(&[true], 0.25));
        let Node::Split(root) = l.root() else {
            panic!()
        };
        let Node::Split(inner) = &*root.second else {
            panic!()
        };
        assert_eq!(inner.ratio, 0.25);
        assert_eq!(root.ratio, 0.5);
    }

    #[test]
    fn focus_moves_by_geometry() {
        let (mut l, a, b) = two_panes();
        let c = l.split(b, Axis::Column, tab(3)).unwrap();
        // a | (b over c)
        assert!(l.move_focus(Direction::Up));
        assert_eq!(l.focus(), b);
        assert!(!l.move_focus(Direction::Up));
        assert!(l.move_focus(Direction::Left));
        assert_eq!(l.focus(), a);
        assert!(!l.move_focus(Direction::Left));
        assert!(l.move_focus(Direction::Right));
        assert_eq!(
            l.focus(),
            b,
            "from a, the nearest right pane is the top one"
        );
        assert!(l.move_focus(Direction::Down));
        assert_eq!(l.focus(), c);
    }

    #[test]
    fn cycle_focus_and_tabs_wrap() {
        let (mut l, a, b) = two_panes();
        l.cycle_focus(1);
        assert_eq!(l.focus(), a);
        l.cycle_focus(-1);
        assert_eq!(l.focus(), b);
        l.add_tab(b, tab(3));
        assert_eq!(l.pane(b).unwrap().active, 1);
        l.cycle_tab(1);
        assert_eq!(l.pane(b).unwrap().active, 0);
        l.cycle_tab(-1);
        assert_eq!(l.pane(b).unwrap().active, 1);
    }

    #[test]
    fn move_tab_between_panes_is_a_view_move() {
        let (mut l, a, b) = two_panes();
        assert!(l.move_tab(TerminalId(2), a));
        assert_eq!(l.pane_count(), 1, "emptied pane collapsed");
        assert!(l.pane(b).is_none());
        assert_eq!(l.pane_of(TerminalId(2)), Some(a));
        assert_eq!(l.terminal_ids().len(), 2);
    }

    #[test]
    fn serialize_round_trip() {
        let (mut l, _, b) = two_panes();
        l.split(b, Axis::Column, tab(3)).unwrap();
        l.set_ratio(&[], 0.3);
        let saved = l.to_saved();
        let json = saved.to_json().unwrap();
        let back = SavedLayout::from_json(&json).unwrap();
        assert_eq!(back, saved);
        assert_eq!(back.pane_count(), 3);
        assert_eq!(back.focus, 2);
        assert!(json.contains("\"type\": \"split\""));
    }

    #[test]
    fn version_4_saves_document_tabs_by_path_and_versions_1_to_3_still_read() {
        let mut l = Layout::new();
        let a = l.focus();
        l.add_tab(a, tab(1));
        l.add_tab(
            a,
            Tab {
                terminal: TerminalId(2),
                spec: TabSpec::document("/ws/tickets/kiln-1/doc.md", "kiln-1 doc"),
            },
        );
        let saved = l.to_saved();
        assert_eq!(saved.version, 4);
        let json = saved.to_json().unwrap();
        assert!(
            json.contains("\"doc\": \"/ws/tickets/kiln-1/doc.md\""),
            "{json}"
        );
        // A plain tab writes no `doc` key.
        assert_eq!(json.matches("\"doc\"").count(), 1);
        assert_eq!(SavedLayout::from_json(&json).unwrap(), saved);
        for old in [1, 2, 3] {
            let text = format!(
                r#"{{"version":{old},"focus":0,"root":{{"type":"pane","active":0,"tabs":[{{"title":"sh","cwd":"/w"}}]}}}}"#
            );
            let read = SavedLayout::from_json(&text).unwrap();
            assert_eq!(read.version, 4, "older files are rewritten as version 4");
            assert_eq!(read.spawn_specs()[0].doc, None);
            assert_eq!(read.spawn_specs()[0].cwd.as_deref(), Some(Path::new("/w")));
        }
    }

    #[test]
    fn diff_tabs_save_by_session_or_ticket_and_file() {
        let mut l = Layout::new();
        let a = l.focus();
        l.add_tab(a, tab(1));
        for (n, target) in [
            (2, DiffTarget::session("0a1b2c3d", "src/lib.rs")),
            (
                3,
                DiffTarget::ticket("kiln-7", Some("/repo".into()), "a/b.txt"),
            ),
        ] {
            l.add_tab(
                a,
                Tab {
                    terminal: TerminalId(n),
                    spec: TabSpec::diff_tab(target),
                },
            );
        }
        let json = l.to_saved().to_json().unwrap();
        assert!(json.contains("\"session\": \"0a1b2c3d\""), "{json}");
        assert!(json.contains("\"file\": \"a/b.txt\""), "{json}");
        let back = SavedLayout::from_json(&json).unwrap();
        assert_eq!(back, l.to_saved());
        let specs = back.spawn_specs();
        assert_eq!(specs[1].title, "lib.rs (1b2c3d)");
        assert_eq!(specs[2].title, "b.txt (kiln-7)");
        assert_eq!(
            specs[2].diff.as_ref().unwrap().repo.as_deref(),
            Some("/repo")
        );
        assert_eq!(specs[0].diff, None);
        // A plain tab writes no `diff` key.
        assert_eq!(json.matches("\"diff\"").count(), 2);
    }

    #[test]
    fn bad_files_are_rejected_and_ratios_clamped() {
        assert!(SavedLayout::from_json("not json").is_err());
        for bad in [0, 5] {
            let text = format!(r#"{{"version":{bad},"root":{{"type":"pane","tabs":[]}}}}"#);
            assert!(
                SavedLayout::from_json(&text)
                    .unwrap_err()
                    .contains("version")
            );
        }
        let wild = r#"{"version":1,"root":{"type":"split","axis":"row","ratio":7.0,
            "first":{"type":"pane","tabs":[{"title":"a"}],"active":9},
            "second":{"type":"pane","tabs":[]}}}"#;
        let s = SavedLayout::from_json(wild).unwrap();
        let SavedNode::Split { ratio, first, .. } = &s.root else {
            panic!()
        };
        assert_eq!(*ratio, MAX_RATIO);
        assert!(matches!(**first, SavedNode::Pane { active: 0, .. }));
    }

    #[test]
    fn load_produces_spawn_specs_in_order() {
        let mut l = Layout::new();
        let a = l.focus();
        l.add_tab(
            a,
            Tab {
                terminal: TerminalId(1),
                spec: TabSpec {
                    title: "one".into(),
                    program: Some("sh".into()),
                    args: vec!["-l".into()],
                    cwd: Some("/work".into()),
                    doc: None,
                    diff: None,
                },
            },
        );
        l.add_tab(a, tab(2));
        l.split(a, Axis::Column, tab(3)).unwrap();
        let saved = l.to_saved();
        let titles: Vec<_> = saved
            .spawn_specs()
            .iter()
            .map(|s| s.title.clone())
            .collect();
        assert_eq!(titles, ["one", "t2", "t3"]);

        let mut next = 100;
        let mut spawned = Vec::new();
        let live = Layout::instantiate(&saved, |spec| {
            next += 1;
            spawned.push(spec.clone());
            Some(TerminalId(next))
        });
        assert_eq!(spawned.len(), 3);
        assert_eq!(spawned[0].program.as_deref(), Some("sh"));
        assert_eq!(spawned[0].cwd.as_deref(), Some(Path::new("/work")));
        assert_eq!(live.pane_count(), 2);
        assert_eq!(
            live.terminal_ids(),
            vec![TerminalId(101), TerminalId(102), TerminalId(103)]
        );
        assert_eq!(live.to_saved(), saved, "instantiate then save is stable");
        assert_eq!(live.focus(), live.panes()[1].id, "focus restored");
    }

    #[test]
    fn failed_spawns_drop_tabs_and_empty_panes() {
        let (l, _, _) = two_panes();
        let saved = l.to_saved();
        let live =
            Layout::instantiate(&saved, |spec| (spec.title == "t2").then_some(TerminalId(9)));
        assert_eq!(live.pane_count(), 1);
        assert_eq!(live.terminal_ids(), vec![TerminalId(9)]);
        let none = Layout::instantiate(&saved, |_| None);
        assert_eq!(none.pane_count(), 1);
        assert!(none.terminal_ids().is_empty());
    }

    #[test]
    fn names_are_validated() {
        for ok in ["work", "my layout", "a-b_c.1", "last"] {
            assert!(valid_layout_name(ok), "{ok}");
        }
        for bad in [
            "",
            ".hidden",
            "a/b",
            "a\\b",
            "..",
            " pad",
            "x:y",
            &"n".repeat(65),
        ] {
            assert!(!valid_layout_name(bad), "{bad}");
        }
    }

    #[test]
    fn store_saves_loads_lists_and_deletes() {
        let tmp = tempfile::tempdir().unwrap();
        let dirs = Dirs::new(tmp.path().join("c"), tmp.path().join("d"));
        let store = LayoutStore::new(&dirs);
        assert_eq!(store.load("work").unwrap(), None);
        assert!(store.list().is_empty());
        let (l, _, _) = two_panes();
        let saved = l.to_saved();
        store.save("work", &saved).unwrap();
        store.save(LAST_LAYOUT, &saved).unwrap();
        assert_eq!(store.load("work").unwrap(), Some(saved));
        assert_eq!(store.list(), ["work"], "`last` is not listed");
        assert!(tmp.path().join("d/layouts/work.json").is_file());
        assert!(matches!(
            store.save("../x", &l.to_saved()),
            Err(Error::InvalidLayoutName(_))
        ));
        std::fs::write(tmp.path().join("d/layouts/broken.json"), "{").unwrap();
        assert!(matches!(store.load("broken"), Err(Error::Parse { .. })));
        assert!(store.delete("work").unwrap());
        assert!(!store.delete("work").unwrap());
    }
}
