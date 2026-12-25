//! Terminal layout: a tree of splits whose leaves are panes, each pane holding tabs.
//!
//! The model references terminals by [`TerminalId`] only and never owns a pty, so moving a tab
//! to another pane or window is a view change. Splits are never saved: only the open document
//! and diff tabs are remembered (`ui_state`). Pure logic: no window, no pty.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::terminal::TerminalId;

pub const MIN_RATIO: f32 = 0.1;
pub const MAX_RATIO: f32 = 0.9;
/// A new pane for a file goes beside the focused one only when each half gets this many pixels.
pub const MIN_BESIDE_WIDTH: f32 = 480.0;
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

/// Where a dragged tab is released on a pane: an edge splits the pane, the middle tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropZone {
    Center,
    Left,
    Right,
    Top,
    Bottom,
}

/// Share of a pane's width or height, from each edge, that splits instead of tabbing.
pub const DROP_EDGE: f32 = 0.25;

impl DropZone {
    /// The zone at `(x, y)` in a pane `w` by `h`, whose first `header` units are the tab bar.
    /// The tab bar is always [`DropZone::Center`]; below it the nearest edge wins.
    pub fn at(x: f32, y: f32, w: f32, h: f32, header: f32) -> Self {
        let body = h - header;
        if y < header || w <= 0.0 || body <= 0.0 {
            return Self::Center;
        }
        let (fx, fy) = (x / w, (y - header) / body);
        let edges = [
            (fx, Self::Left),
            (1.0 - fx, Self::Right),
            (fy, Self::Top),
            (1.0 - fy, Self::Bottom),
        ];
        edges
            .into_iter()
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .filter(|(d, _)| *d < DROP_EDGE)
            .map_or(Self::Center, |(_, zone)| zone)
    }

    /// The axis of the split this zone makes, and whether the dropped tab comes first.
    pub fn split(self) -> Option<(Axis, bool)> {
        match self {
            Self::Center => None,
            Self::Left => Some((Axis::Row, true)),
            Self::Right => Some((Axis::Row, false)),
            Self::Top => Some((Axis::Column, true)),
            Self::Bottom => Some((Axis::Column, false)),
        }
    }

    /// The part of the pane the dropped tab would take, in the unit square.
    pub fn preview(self) -> Rect {
        let (mut x, mut y, mut w, mut h) = (0.0, 0.0, 1.0, 1.0);
        match self {
            Self::Center => {}
            Self::Left => w = 0.5,
            Self::Right => (x, w) = (0.5, 0.5),
            Self::Top => h = 0.5,
            Self::Bottom => (y, h) = (0.5, 0.5),
        }
        Rect { x, y, w, h }
    }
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
    /// A document tab: the file the viewer shows. Such a tab has no terminal; the
    /// other fields are unused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc: Option<PathBuf>,
    /// A diff tab: one file's diff in a Session or a whole Ticket. Such a tab has
    /// no terminal either.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<DiffTarget>,
    /// A File tab: the text file it edits. Such a tab has no terminal either.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<PathBuf>,
    /// A graph tab: the ID of the Ticket whose graph it draws. Such a tab has no terminal
    /// either.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph: Option<String>,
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
    /// A repository diff from the sidebar (`repo` set, no Session or Ticket): the commit or tree
    /// it starts at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// Where a repository diff ends; absent means the working tree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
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

    pub fn range(
        repo: impl Into<String>,
        file: impl Into<String>,
        from: impl Into<String>,
        to: Option<String>,
    ) -> Self {
        Self {
            repo: Some(repo.into()),
            file: file.into(),
            from: Some(from.into()),
            to,
            ..Self::default()
        }
    }

    /// Tab title: `<file name> (<session short id>|<ticket>|<repository>)`.
    pub fn title(&self) -> String {
        let name = self.file.rsplit('/').next().unwrap_or(&self.file);
        match (&self.session, &self.ticket) {
            (Some(s), _) => format!("{name} ({})", crate::session::short_id(s)),
            (None, Some(t)) => format!("{name} ({t})"),
            _ => match self.repo.as_deref() {
                Some(r) => format!("{name} ({})", r.rsplit(['/', '\\']).next().unwrap_or(r)),
                None => name.to_owned(),
            },
        }
    }
}

impl TabSpec {
    /// A File, diff, document or graph tab: it has no terminal.
    pub fn is_viewer(&self) -> bool {
        self.file.is_some() || self.diff.is_some() || self.doc.is_some() || self.graph.is_some()
    }

    /// A graph tab of the Ticket `ticket`.
    pub fn graph_tab(ticket: impl Into<String>) -> Self {
        let ticket = ticket.into();
        Self {
            title: format!("Graph of {ticket}"),
            graph: Some(ticket),
            ..Self::default()
        }
    }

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
    /// A File tab for `path`, titled with the file's name.
    pub fn file_tab(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let title = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        Self {
            title,
            file: Some(path),
            ..Self::default()
        }
    }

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
    maximised: Option<PaneId>,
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
            maximised: None,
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
            self.focus_on(pane);
        }
        ok
    }

    /// The pane that fills the terminal area. It is always the focused one: focusing another
    /// ends it, as do a split, a drop and closing it. Never stored.
    pub fn maximised(&self) -> Option<PaneId> {
        self.maximised
    }

    /// Whether `pane` is on screen: all are, unless another one is maximised.
    pub fn shows(&self, pane: PaneId) -> bool {
        self.maximised.is_none_or(|m| m == pane)
    }

    /// Maximises the focused pane, or brings the split back. A single pane does nothing.
    /// Returns whether anything changed.
    pub fn toggle_maximised(&mut self) -> bool {
        if self.maximised.take().is_some() {
            return true;
        }
        if self.pane_count() < 2 {
            return false;
        }
        self.maximised = Some(self.focus);
        true
    }

    fn focus_on(&mut self, pane: PaneId) {
        self.focus = pane;
        if self.maximised != Some(pane) {
            self.maximised = None;
        }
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
        self.split_at(pane, axis, tab, false)
    }

    /// [`Layout::split`], with the new pane first (left or above) when `before`.
    pub fn split_at(&mut self, pane: PaneId, axis: Axis, tab: Tab, before: bool) -> Option<PaneId> {
        let new_id = PaneId(self.next_pane);
        let new_pane = Pane {
            id: new_id,
            tabs: vec![tab],
            active: 0,
        };
        fn walk(n: &mut Node, target: PaneId, axis: Axis, new_pane: &Pane, before: bool) -> bool {
            match n {
                Node::Pane(p) if p.id == target => {
                    let old = std::mem::replace(p, empty_pane(PaneId(0)));
                    let (mut first, mut second) = (old, new_pane.clone());
                    if before {
                        std::mem::swap(&mut first, &mut second);
                    }
                    *n = Node::Split(Split {
                        axis,
                        ratio: 0.5,
                        first: Box::new(Node::Pane(first)),
                        second: Box::new(Node::Pane(second)),
                    });
                    true
                }
                Node::Pane(_) => false,
                Node::Split(s) => {
                    walk(&mut s.first, target, axis, new_pane, before)
                        || walk(&mut s.second, target, axis, new_pane, before)
                }
            }
        }
        if !walk(&mut self.root, pane, axis, &new_pane, before) {
            return None;
        }
        self.next_pane += 1;
        self.focus_on(new_id);
        Some(new_id)
    }

    /// Adds a tab that is not in the layout where it was dropped on `pane`: an edge zone splits
    /// the pane, the middle adds a tab, before the tab of `before` when that one is in the pane.
    /// An empty pane just takes the tab.
    pub fn insert_tab(
        &mut self,
        pane: PaneId,
        tab: Tab,
        zone: DropZone,
        before: Option<TerminalId>,
    ) -> bool {
        let Some(empty) = self.pane(pane).map(|p| p.tabs.is_empty()) else {
            return false;
        };
        self.maximised = None;
        if let Some((axis, first)) = zone.split().filter(|_| !empty) {
            return self.split_at(pane, axis, tab, first).is_some();
        }
        let Some(p) = self.pane_mut(pane) else {
            return false;
        };
        let index = before
            .and_then(|b| p.tabs.iter().position(|t| t.terminal == b))
            .unwrap_or(p.tabs.len());
        p.tabs.insert(index, tab);
        p.active = index;
        self.focus_on(pane);
        true
    }

    /// The pane a file opens in without covering a terminal: the focused one, else the first,
    /// that shows a File, diff or document tab. An empty focused pane covers nothing either.
    pub fn viewer_pane(&self) -> Option<PaneId> {
        let shows = |p: &Pane| p.active_tab().is_some_and(|t| t.spec.is_viewer());
        let focused = self.pane(self.focus)?;
        if focused.tabs.is_empty() || shows(focused) {
            return Some(self.focus);
        }
        self.panes().into_iter().find(|p| shows(p)).map(|p| p.id)
    }

    /// Adds `tab` to [`Layout::viewer_pane`], else to a new half of the focused pane, which is
    /// `width` pixels wide: at its right, or below when the halves would be too narrow. The
    /// tab's pane gets the focus.
    pub fn open_beside(&mut self, tab: Tab, width: Option<f32>) -> bool {
        if let Some(pane) = self.viewer_pane() {
            self.focus_on(pane);
            return self.add_tab(pane, tab);
        }
        let narrow = width.is_some_and(|w| w / 2.0 < MIN_BESIDE_WIDTH);
        let axis = if narrow { Axis::Column } else { Axis::Row };
        self.split(self.focus, axis, tab).is_some()
    }

    /// Whether `terminal` is a File, diff or document tab hidden behind a terminal in its pane.
    pub fn is_behind_terminal(&self, terminal: TerminalId) -> bool {
        if !self.tab(terminal).is_some_and(|t| t.spec.is_viewer()) {
            return false;
        }
        self.pane_of(terminal)
            .and_then(|p| self.pane(p))
            .and_then(Pane::active_tab)
            .is_some_and(|front| front.terminal != terminal && !front.spec.is_viewer())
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
        if self.maximised == Some(id) || self.pane_count() < 2 {
            self.maximised = None;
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
        self.focus_on(pane);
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
            self.focus_on(ids[(i as i32 + delta).rem_euclid(n) as usize]);
        }
    }

    /// Moves a tab to another pane (view move; the terminal is untouched). An emptied source
    /// pane is closed.
    ///
    /// At `self.add_tab(to, tab);`: Add first so `to` survives the source pane collapsing.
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
        self.add_tab(to, tab);
        self.close_tab_only(terminal, to);
        self.focus_on(to);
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
                if p.active > idx {
                    p.active -= 1;
                }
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
                self.focus_on(id);
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    fn file(n: u64) -> Tab {
        Tab {
            terminal: TerminalId(n),
            spec: TabSpec::file_tab(format!("f{n}")),
        }
    }

    fn term(n: u64) -> Tab {
        Tab {
            terminal: TerminalId(n),
            spec: TabSpec::default(),
        }
    }

    /// At `for n in [2, 3, 4]`: The last tab gone: the pane closes and the terminal has the focus.
    #[test]
    fn a_file_opens_beside_the_terminal_and_the_next_one_joins_it() {
        let mut l = Layout::new();
        let first = l.focus();
        l.add_tab(first, term(1));
        assert!(l.open_beside(file(2), Some(1000.0)));
        let beside = l.focus();
        assert_ne!(beside, first);
        assert!(matches!(l.root(), Node::Split(s) if s.axis == Axis::Row && s.ratio == 0.5));
        assert_eq!(
            l.pane(first).unwrap().active_tab().unwrap().terminal,
            TerminalId(1)
        );

        l.set_focus(first);
        assert!(l.open_beside(file(3), Some(1000.0)));
        assert!(l.open_beside(file(4), Some(100.0)));
        assert_eq!(l.pane_count(), 2);
        assert_eq!(l.pane_of(TerminalId(3)), Some(beside));
        assert_eq!(l.pane_of(TerminalId(4)), Some(beside));
        assert_eq!(l.focus(), beside);

        for n in [2, 3, 4] {
            assert!(l.close_tab(TerminalId(n)));
        }
        assert_eq!((l.pane_count(), l.focus()), (1, first));
    }

    /// Three panes; the last split off has the focus and is maximised.
    fn maximised() -> (Layout, [PaneId; 3]) {
        let tab = |n| Tab {
            terminal: TerminalId(n),
            spec: TabSpec::default(),
        };
        let mut l = Layout::new();
        let a = l.focus();
        l.add_tab(a, tab(1));
        let b = l.split(a, Axis::Row, tab(2)).unwrap();
        let c = l.split(b, Axis::Column, tab(3)).unwrap();
        assert!(l.toggle_maximised());
        assert_eq!(l.maximised(), Some(c));
        (l, [a, b, c])
    }

    #[test]
    fn a_single_pane_is_not_maximised() {
        let mut l = Layout::new();
        assert!(!l.toggle_maximised());
        assert_eq!(l.maximised(), None);
    }

    #[test]
    fn the_toggle_keeps_the_split_and_its_sizes() {
        let (mut l, [a, _, c]) = maximised();
        assert!(l.shows(c) && !l.shows(a));
        let rects = l.rects();
        assert!(l.toggle_maximised());
        assert_eq!((l.maximised(), l.focus()), (None, c));
        assert!(l.shows(a));
        assert_eq!(l.rects(), rects);
    }

    #[test]
    fn whatever_focuses_a_hidden_pane_ends_it() {
        let ends = |what: &str, f: &dyn Fn(&mut Layout, [PaneId; 3])| {
            let (mut l, panes) = maximised();
            f(&mut l, panes);
            assert_eq!(l.maximised(), None, "{what}");
        };
        ends("set_focus", &|l, [a, ..]| assert!(l.set_focus(a)));
        ends("move_focus", &|l, _| assert!(l.move_focus(Direction::Up)));
        ends("cycle_focus", &|l, _| l.cycle_focus(1));
        ends("activate", &|l, _| assert!(l.activate(TerminalId(1))));
        ends("split", &|l, [_, _, c]| {
            let tab = Tab {
                terminal: TerminalId(4),
                spec: TabSpec::default(),
            };
            assert!(l.split(c, Axis::Row, tab).is_some());
        });
        ends("a drop", &|l, [_, _, c]| {
            let tab = Tab {
                terminal: TerminalId(4),
                spec: TabSpec::default(),
            };
            assert!(l.insert_tab(c, tab, DropZone::Center, None));
        });
        ends("closing it", &|l, [_, _, c]| {
            l.close_pane(c);
        });
        ends("closing its last tab", &|l, _| {
            assert!(l.close_tab(TerminalId(3)));
        });
    }

    #[test]
    fn it_outlasts_a_hidden_pane_closing_until_only_one_is_left() {
        let (mut l, [a, b, c]) = maximised();
        assert!(l.set_focus(c));
        l.close_pane(a);
        assert_eq!(l.maximised(), Some(c));
        l.close_pane(b);
        assert_eq!(l.maximised(), None);
    }

    #[test]
    fn the_focused_viewer_pane_comes_first() {
        let mut l = Layout::new();
        let first = l.focus();
        l.add_tab(first, term(1));
        let a = l.split(first, Axis::Row, file(2)).unwrap();
        let b = l.split(a, Axis::Row, file(3)).unwrap();
        assert_eq!(l.viewer_pane(), Some(b));
        l.set_focus(first);
        assert_eq!(l.viewer_pane(), Some(a));
    }

    #[test]
    fn a_narrow_pane_is_halved_below() {
        for (width, axis) in [(959.0, Axis::Column), (960.0, Axis::Row)] {
            let mut l = Layout::new();
            l.add_tab(l.focus(), term(1));
            assert!(l.open_beside(file(2), Some(width)));
            assert!(
                matches!(l.root(), Node::Split(s) if s.axis == axis),
                "{width}"
            );
        }
    }

    #[test]
    fn an_empty_pane_takes_the_file() {
        let mut l = Layout::new();
        assert!(l.open_beside(file(1), None));
        assert_eq!(l.pane_count(), 1);
    }

    /// At `l.add_tab(pane, term(4));`: A terminal behind a terminal is not moved.
    #[test]
    fn a_file_behind_a_terminal_is_covered() {
        let mut l = Layout::new();
        let pane = l.focus();
        l.add_tab(pane, file(1));
        assert!(!l.is_behind_terminal(TerminalId(1)));
        l.add_tab(pane, term(2));
        assert!(l.is_behind_terminal(TerminalId(1)));
        assert!(!l.is_behind_terminal(TerminalId(2)));
        l.add_tab(pane, term(4));
        assert!(!l.is_behind_terminal(TerminalId(2)));
        l.add_tab(pane, file(3));
        assert!(!l.is_behind_terminal(TerminalId(1)));
    }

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
    fn moving_a_hidden_tab_away_keeps_the_shown_one() {
        let (mut l, a, b) = two_panes();
        assert!(l.add_tab(b, tab(3)));
        assert!(l.add_tab(b, tab(4)));
        assert!(l.activate(TerminalId(3)));
        assert!(l.move_tab(TerminalId(2), a));
        let shown = l.pane(b).and_then(Pane::active_tab).map(|t| t.terminal);
        assert_eq!(shown, Some(TerminalId(3)));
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

    /// At `assert_eq!(at(20.0, 60.0), DropZone::Left);`: In a corner the edge that is nearer, in
    /// shares of the size, wins.
    #[test]
    fn drop_zones_follow_the_nearest_edge_below_the_tab_bar() {
        let at = |x, y| DropZone::at(x, y, 400.0, 230.0, 30.0);
        assert_eq!(at(200.0, 130.0), DropZone::Center);
        assert_eq!(at(10.0, 130.0), DropZone::Left);
        assert_eq!(at(390.0, 130.0), DropZone::Right);
        assert_eq!(at(200.0, 35.0), DropZone::Top);
        assert_eq!(at(200.0, 225.0), DropZone::Bottom);
        assert_eq!(at(10.0, 10.0), DropZone::Center, "the tab bar tabs");
        assert_eq!(at(20.0, 60.0), DropZone::Left);
        assert_eq!(at(80.0, 34.0), DropZone::Top);
        assert_eq!(DropZone::at(1.0, 1.0, 0.0, 0.0, 30.0), DropZone::Center);
    }

    #[test]
    fn insert_tab_splits_on_the_zone_side() {
        for (zone, x, y) in [
            (DropZone::Left, 0.0, 0.0),
            (DropZone::Right, 0.5, 0.0),
            (DropZone::Top, 0.0, 0.0),
            (DropZone::Bottom, 0.0, 0.5),
        ] {
            let mut l = Layout::new();
            let a = l.focus();
            l.add_tab(a, tab(1));
            assert!(l.insert_tab(a, tab(2), zone, None));
            let new = l.pane_of(TerminalId(2)).unwrap();
            assert_ne!(new, a);
            assert_eq!(l.focus(), new);
            let r = l.rects().into_iter().find(|r| r.0 == new).unwrap().1;
            assert_eq!((r.x, r.y), (x, y), "{zone:?}");
        }
    }

    #[test]
    fn insert_tab_in_the_middle_goes_before_the_named_tab() {
        let mut l = Layout::new();
        let a = l.focus();
        l.add_tab(a, tab(1));
        l.add_tab(a, tab(2));
        assert!(l.insert_tab(a, tab(3), DropZone::Center, Some(TerminalId(2))));
        assert_eq!(
            l.terminal_ids(),
            [TerminalId(1), TerminalId(3), TerminalId(2)]
        );
        assert_eq!(l.pane(a).unwrap().active, 1);
    }

    #[test]
    fn an_edge_drop_on_an_empty_pane_does_not_split() {
        let mut l = Layout::new();
        let a = l.focus();
        assert!(l.insert_tab(a, tab(1), DropZone::Left, None));
        assert_eq!(l.pane_count(), 1);
    }

    #[test]
    fn document_and_diff_tab_specs_round_trip() {
        let doc = TabSpec::document("/ws/tickets/kiln-7/doc.md", "kiln-7 doc");
        let diff = TabSpec::diff_tab(DiffTarget::session("01a297f1437c943970f2", "src/b.txt"));
        for spec in [doc, diff] {
            let json = serde_json::to_string(&spec).unwrap();
            assert_eq!(serde_json::from_str::<TabSpec>(&json).unwrap(), spec);
        }
    }
}
