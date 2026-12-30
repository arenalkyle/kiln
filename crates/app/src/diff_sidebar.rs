//! The diff sidebar (17.2): one group per worktree the focused Session edited in, a selector
//! (Uncommitted, All, single commits or a shift-clicked range), the changed files by folder, their
//! changes unfolded in place, and Review when a reviewer is chosen. The data comes from the background
//! poll ([`crate::diff_poll`]); this view only paints it. All rows are one virtualised list.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Bounds, ClickEvent, Context, Entity, FocusHandle, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, Pixels, Render, Role, ScrollEvent, SharedString,
    UniformListScrollHandle, Window, actions, canvas, div, font, prelude::*, px, relative, rems,
    uniform_list,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{ActiveTheme, Disableable, IconName, Selectable, Sizable};
use kiln_core::git::patch::{self, FilePatch, Row as PatchRow};
use kiln_core::layout::DiffTarget;
use kiln_core::repos::{self, PrBases, Selection};
use kiln_core::review;
use kiln_core::terminal::TerminalId;
use kiln_core::ui_state::{load_diff_wrap, save_diff_wrap};
use kiln_core::windows::MAIN_WINDOW;
use kiln_core::{Dirs, Workspace};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::diff_poll::{self, PollInput, PollState, RepoView};
use crate::diff_view::{CHAR_W, LineCut, num_width, patch_row, shown_text};
use crate::motion::{IconSwap, busy_after, pulse};
use crate::terminal_area::TerminalArea;
use crate::tokens::{HIT_TARGET, space, text};
use crate::ui::{Pulses, paint_probe};
use crate::warnings_model;
use crate::writes::Writes;

actions!(kiln_diff_panel, [ToggleDiffPanel]);

const ROW_HEIGHT: f32 = 28.0;
/// The poll's pace while the sidebar shows, and while it is closed (tracking only).
const OPEN_EVERY: Duration = Duration::from_secs(2);
const CLOSED_EVERY: Duration = Duration::from_secs(10);
/// Commits listed before "show all".
const COMMITS_SHOWN: usize = 6;
/// Rows of one unfolded file; the rest is for a tab.
const PATCH_CAP: usize = 500;

/// One row of the list. Numbers index the repositories and their commits and files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Repo(usize),
    Review(usize),
    Mode(usize),
    Commit(usize, usize),
    MoreCommits(usize),
    Clean(usize),
    /// The folder of the files below it, named by the first of them.
    Folder(usize, usize),
    File(usize, usize),
    /// A row of an unfolded file's patch.
    Diff(usize, usize, PatchRow, Option<(usize, usize)>),
    /// Why an unfolded file shows no lines, or that there are more.
    DiffNote(usize, usize, DiffNote),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffNote {
    Loading,
    Failed,
    NoText,
    More,
}

/// The folder of a file, by its path in the repository; empty at the top.
fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// `path` as a row under `folder` names it.
fn in_folder<'a>(path: &'a str, folder: &str) -> &'a str {
    path.strip_prefix(folder)
        .and_then(|rest| rest.strip_prefix('/'))
        .unwrap_or(path)
}

/// The rows for `repos`.
pub fn build_rows(
    repos: &[RepoView],
    unfolded: &HashSet<(PathBuf, String)>,
    folded: &HashSet<(PathBuf, String)>,
    all_commits: &HashSet<PathBuf>,
    columns: Option<usize>,
    reviewed: impl Fn(&Path) -> bool,
) -> Vec<Row> {
    let mut rows = Vec::new();
    for (r, repo) in repos.iter().enumerate() {
        rows.push(Row::Repo(r));
        if repo.review.is_some() || reviewed(&repo.root) {
            rows.push(Row::Review(r));
        }
        rows.push(Row::Mode(r));
        let shown = if all_commits.contains(&repo.root) {
            repo.commits.len()
        } else {
            repo.commits.len().min(COMMITS_SHOWN)
        };
        rows.extend((0..shown).map(|c| Row::Commit(r, c)));
        if shown < repo.commits.len() {
            rows.push(Row::MoreCommits(r));
        }
        if repo.files.is_empty() {
            rows.push(Row::Clean(r));
        }
        // By folder, the top-level files first; within one, the order of the paths stays.
        let mut order: Vec<usize> = (0..repo.files.len()).collect();
        order.sort_by_key(|&f| folder_of(&repo.files[f].change.path));
        let mut group = "";
        for f in order {
            let path = &repo.files[f].change.path;
            let folder = folder_of(path);
            if folder != group {
                group = folder;
                rows.push(Row::Folder(r, f));
            }
            if !folder.is_empty() && folded.contains(&(repo.root.clone(), folder.to_owned())) {
                continue;
            }
            rows.push(Row::File(r, f));
            if !unfolded.contains(&(repo.root.clone(), path.clone())) {
                continue;
            }
            let note = |n| Row::DiffNote(r, f, n);
            match repo.patches.get(path) {
                None => rows.push(note(DiffNote::Loading)),
                Some(Err(_)) => rows.push(note(DiffNote::Failed)),
                Some(Ok(p)) if p.binary || p.hunks.is_empty() => rows.push(note(DiffNote::NoText)),
                Some(Ok(p)) => {
                    let lines = patch::rows(p, &HashSet::new());
                    let more = lines.len() > PATCH_CAP;
                    for l in lines.into_iter().take(PATCH_CAP) {
                        match (columns, l) {
                            (Some(columns), PatchRow::Line { hunk, line }) => {
                                let text = shown_text(&p.hunks[hunk].lines[line]);
                                rows.extend(
                                    wrap_ranges(&text, columns)
                                        .into_iter()
                                        .map(|c| Row::Diff(r, f, l, Some((c.start, c.end)))),
                                );
                            }
                            _ => rows.push(Row::Diff(r, f, l, None)),
                        }
                    }
                    if more {
                        rows.push(note(DiffNote::More));
                    }
                }
            }
        }
    }
    rows
}

fn wrap_ranges(text: &str, columns: usize) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let (mut start, mut used) = (0, 0);
    for (at, c) in text.char_indices() {
        let width = c.width().unwrap_or(0);
        if used + width > columns && at > start {
            ranges.push(start..at);
            (start, used) = (at, 0);
        }
        used += width;
    }
    ranges.push(start..text.len());
    ranges
}

pub(crate) fn max_shift(longest: usize, advance: f32, cell: f32) -> f32 {
    (advance * (longest + 2) as f32 - cell).max(0.0)
}

fn longest_line(patch: &FilePatch) -> usize {
    patch::rows(patch, &HashSet::new())
        .into_iter()
        .take(PATCH_CAP)
        .filter_map(|row| match row {
            PatchRow::Line { hunk, line } => {
                Some(shown_text(&patch.hunks[hunk].lines[line]).width())
            }
            _ => None,
        })
        .max()
        .unwrap_or(0)
}

/// The selection a click on commit `clicked` makes: that commit, or with shift the range from
/// `anchor` to it. `ids` are newest first.
pub fn commit_selection(
    ids: &[&str],
    anchor: Option<&str>,
    clicked: &str,
    shift: bool,
) -> Selection {
    let at = |id: &str| ids.iter().position(|i| *i == id);
    let (Some(a), Some(b)) = (at(anchor.filter(|_| shift).unwrap_or(clicked)), at(clicked)) else {
        return Selection::Commits {
            newest: clicked.to_owned(),
            oldest: clicked.to_owned(),
        };
    };
    Selection::Commits {
        newest: ids[a.min(b)].to_owned(),
        oldest: ids[a.max(b)].to_owned(),
    }
}

/// Whether the commit at `ix` is inside the selection.
fn selected_commit(repo: &RepoView, ix: usize) -> bool {
    match &repo.selection {
        Selection::Uncommitted => false,
        Selection::All => true,
        Selection::Commits { newest, oldest } => {
            let at = |id: &str| repo.commits.iter().position(|c| c.id == id);
            matches!((at(newest), at(oldest)), (Some(n), Some(o)) if n <= ix && ix <= o)
        }
    }
}

/// Lines added and removed, in their colours.
fn stat(added: Option<u64>, removed: Option<u64>, theme: &gpui_component::Theme) -> gpui::Div {
    let row = div()
        .flex()
        .flex_none()
        .gap(space::XS)
        .font_weight(gpui::FontWeight::BOLD);
    match (added, removed) {
        (Some(a), Some(r)) => row
            .child(div().text_color(theme.success).child(format!("+{a}")))
            .child(div().text_color(theme.danger).child(format!("\u{2212}{r}"))),
        _ => row.text_color(theme.muted_foreground).child("binary"),
    }
}

fn totals(repo: &RepoView) -> (u64, u64) {
    repo.files.iter().fold((0, 0), |(a, r), f| {
        (
            a + f.change.added.unwrap_or(0),
            r + f.change.removed.unwrap_or(0),
        )
    })
}

fn name_of(root: &Path) -> String {
    root.file_name().map_or_else(
        || root.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

pub struct DiffSidebar {
    ws: Workspace,
    dirs: Dirs,
    area: Entity<TerminalArea>,
    visible: bool,
    /// Away while a poll runs, so polls never overlap.
    state: Option<PollState>,
    again: bool,
    /// Bumped by every click that changes what to load; an older poll's result is dropped.
    generation: u64,
    polled_at: Instant,
    loaded: bool,
    /// The terminal in front at the last poll.
    focused: Option<kiln_core::terminal::TerminalId>,
    /// Why `repos` is empty.
    empty: &'static str,
    repos: Vec<RepoView>,
    rows: Vec<Row>,
    selections: HashMap<PathBuf, Selection>,
    anchors: HashMap<PathBuf, String>,
    unfolded: HashSet<(PathBuf, String)>,
    /// The folded folders, by repository and path.
    folded: HashSet<(PathBuf, String)>,
    all_commits: HashSet<PathBuf>,
    reviewing: Option<PathBuf>,
    /// What came of the last review of a repository; true for a failure.
    notes: HashMap<PathBuf, (String, bool)>,
    pr_bases: Arc<Mutex<PrBases>>,
    pr_asking: HashSet<(PathBuf, String)>,
    pulses: Pulses,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
    wrap: bool,
    bounds: Option<Bounds<Pixels>>,
    advance: f32,
    longest: HashMap<(PathBuf, String), usize>,
    offsets: HashMap<(PathBuf, String), f32>,
    last: Option<(PathBuf, String)>,
    writes: Writes,
}

impl DiffSidebar {
    pub fn new(
        ws: Workspace,
        dirs: Dirs,
        area: Entity<TerminalArea>,
        visible: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let wrap = load_diff_wrap(&dirs);
        let this = Self {
            ws,
            dirs,
            area,
            visible,
            state: Some(PollState::default()),
            again: false,
            generation: 0,
            polled_at: Instant::now()
                .checked_sub(CLOSED_EVERY)
                .unwrap_or_else(Instant::now),
            loaded: false,
            focused: None,
            empty: "",
            repos: Vec::new(),
            rows: Vec::new(),
            selections: HashMap::new(),
            anchors: HashMap::new(),
            unfolded: HashSet::new(),
            folded: HashSet::new(),
            all_commits: HashSet::new(),
            reviewing: None,
            notes: HashMap::new(),
            pr_bases: Arc::default(),
            pr_asking: HashSet::new(),
            pulses: Pulses::default(),
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle().tab_stop(true),
            wrap,
            bounds: None,
            advance: CHAR_W,
            longest: HashMap::new(),
            offsets: HashMap::new(),
            last: None,
            writes: Writes::default(),
        };
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let alive = this.update(cx, |this, cx| {
                    let every = if this.visible {
                        OPEN_EVERY
                    } else {
                        CLOSED_EVERY
                    };
                    let focused = this.area.read(cx).active_terminal(MAIN_WINDOW);
                    if this.visible && focused.is_some() && focused != this.focused {
                        this.focused = focused;
                        this.refresh(cx);
                    } else if this.state.is_some() && this.polled_at.elapsed() >= every {
                        this.poll(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        this
    }

    /// "also Session 2" for a changed file another live Session edited too.
    pub fn also(&self, repo: &RepoView, path: &str, cx: &gpui::App) -> Option<String> {
        let editors = repo.editors.get(path)?;
        let area = self.area.read(cx);
        let focused = area
            .active_terminal(MAIN_WINDOW)
            .and_then(|t| area.session_in(t))
            .map(|s| s.id.as_str());
        warnings_model::also(editors, focused, |id| area.session_name(id))
    }

    pub fn repos(&self) -> &[RepoView] {
        &self.repos
    }

    /// A file is unfolded.
    pub fn is_unfolded(&self) -> bool {
        self.rows
            .iter()
            .any(|r| matches!(r, Row::Diff(..) | Row::DiffNote(..)))
    }

    pub fn reviewing(&self) -> bool {
        self.reviewing.is_some()
    }

    #[cfg(test)]
    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible != visible {
            self.visible = visible;
            if visible {
                self.refresh(cx);
            }
        }
    }

    /// Loads again now, or as soon as the running poll is done.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.poll(cx);
    }

    fn poll(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.state.take() else {
            self.again = true;
            return;
        };
        self.again = false;
        self.polled_at = Instant::now();
        let area = self.area.read(cx);
        let input = PollInput {
            shared_files: warnings_model::shared_files(area.digests()),
            terminals: area.service().clone(),
            ids: area.windows().terminal_ids(),
            sessions: area.sessions().to_vec(),
            focused: area.active_terminal(MAIN_WINDOW),
            events_dir: self.dirs.events_dir(),
            reviews_file: self.dirs.reviews_file(),
            open: self.visible,
            selections: self.selections.clone(),
            unfolded: self.unfolded.clone(),
            pr_bases: self.pr_bases.clone(),
        };
        let generation = self.generation;
        cx.spawn(async move |this, cx| {
            let (state, repos) = cx
                .background_executor()
                .spawn(async move { diff_poll::poll(state, &input) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let empty = state.empty_text();
                this.state = Some(state);
                if let Some(repos) = repos
                    && generation == this.generation
                {
                    let changed = !this.loaded || this.repos != repos || this.empty != empty;
                    this.empty = empty;
                    this.loaded = true;
                    this.repos = repos;
                    this.ask_pr_bases(cx);
                    if changed {
                        this.rebuild(cx);
                    }
                }
                if this.again {
                    this.poll(cx);
                }
            });
        })
        .detach();
    }

    /// Asks `gh` for the base of each listed branch whose answer is old, off the UI thread.
    fn ask_pr_bases(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        let stale: Vec<(PathBuf, String)> = self
            .repos
            .iter()
            .filter_map(|r| Some((r.root.clone(), r.branch.clone()?)))
            .filter(|(root, branch)| {
                self.pr_bases
                    .lock()
                    .is_ok_and(|p| !p.fresh(root, branch, now))
            })
            .collect();
        for key in stale {
            if !self.pr_asking.insert(key.clone()) {
                continue;
            }
            let root = key.0.clone();
            cx.spawn(async move |this, cx| {
                let base = cx
                    .background_executor()
                    .spawn(async move { repos::pr_base(&["gh"], &root) })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.pr_asking.remove(&key);
                    let known = base.is_some();
                    if let Ok(mut p) = this.pr_bases.lock() {
                        p.store(&key.0, &key.1, base, Instant::now());
                    }
                    if known {
                        this.refresh(cx);
                    }
                });
            })
            .detach();
        }
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        self.rebuild_rows();
        cx.notify();
    }

    fn rebuild_rows(&mut self) {
        let columns = self.columns();
        self.longest = self
            .unfolded
            .iter()
            .filter_map(|(root, path)| {
                let longest = longest_line(self.patch_of(root, path)?);
                Some(((root.clone(), path.clone()), longest))
            })
            .collect();
        let notes = &self.notes;
        let reviewing = self.reviewing.as_deref();
        self.rows = build_rows(
            &self.repos,
            &self.unfolded,
            &self.folded,
            &self.all_commits,
            columns,
            |root| notes.contains_key(root) || reviewing == Some(root),
        );
    }

    fn patch_of(&self, root: &Path, path: &str) -> Option<&FilePatch> {
        let repo = self.repos.iter().find(|r| r.root == root)?;
        repo.patches.get(path)?.as_ref().ok()
    }

    pub(crate) fn cell(&self, root: &Path, path: &str) -> Option<f32> {
        let width = f32::from(self.bounds?.size.width);
        let numbers = f32::from(num_width(self.patch_of(root, path)?));
        Some(width - 2.0 * numbers - 2.0 * CHAR_W)
    }

    fn columns(&self) -> Option<usize> {
        if !self.wrap {
            return None;
        }
        self.unfolded
            .iter()
            .filter_map(|(root, path)| self.cell(root, path))
            .reduce(f32::min)
            .map(|cell| ((cell / self.advance) as usize).max(1))
    }

    fn limit(&self, root: &Path, path: &str) -> f32 {
        let longest = self.longest.get(&(root.to_path_buf(), path.to_owned()));
        match (longest, self.cell(root, path)) {
            (Some(longest), Some(cell)) => max_shift(*longest, self.advance, cell),
            _ => 0.0,
        }
    }

    pub(crate) fn offset(&self, root: &Path, path: &str) -> f32 {
        if self.wrap {
            return 0.0;
        }
        let stored = self.offsets.get(&(root.to_path_buf(), path.to_owned()));
        stored.copied().unwrap_or(0.0).min(self.limit(root, path))
    }

    fn shift_to(&mut self, key: &(PathBuf, String), to: f32, cx: &mut Context<Self>) {
        let to = to.clamp(0.0, self.limit(&key.0, &key.1));
        if to != self.offset(&key.0, &key.1) {
            self.offsets.insert(key.clone(), to);
            cx.notify();
        }
    }

    fn wheel(&mut self, key: &(PathBuf, String), e: &ScrollEvent, cx: &mut Context<Self>) {
        if self.wrap {
            return;
        }
        let delta = e.delta.pixel_delta(px(ROW_HEIGHT));
        let (x, y) = (f32::from(delta.x), f32::from(delta.y));
        let sideways = if x.abs() > y.abs() {
            x
        } else if e.modifiers.shift {
            y
        } else {
            return;
        };
        let to = self.offset(&key.0, &key.1) - sideways;
        self.shift_to(key, to, cx);
        cx.stop_propagation();
    }

    fn key_down(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.wrap || e.keystroke.modifiers.modified() {
            return;
        }
        let Some(key) = self.last.clone() else {
            return;
        };
        let at = self.offset(&key.0, &key.1);
        let to = match e.keystroke.key.as_str() {
            "left" => at - 8.0 * self.advance,
            "right" => at + 8.0 * self.advance,
            "home" => 0.0,
            _ => return,
        };
        self.shift_to(&key, to, cx);
        cx.stop_propagation();
    }

    fn toggle_wrap(&mut self, cx: &mut Context<Self>) {
        self.wrap = !self.wrap;
        self.offsets.clear();
        self.rebuild(cx);
        let wrap = self.wrap;
        let Some(turn) = self.writes.begin("diff-wrap", &wrap.to_string()) else {
            return;
        };
        let id = turn.id;
        let dirs = self.dirs.clone();
        let job = cx.background_spawn(turn.run(move || save_diff_wrap(&dirs, wrap)));
        cx.spawn(async move |this, cx| {
            let _ = job.await;
            let _ = this.update(cx, |this, _| this.writes.finish(id));
        })
        .detach();
    }

    pub fn select(&mut self, root: &Path, selection: Selection, cx: &mut Context<Self>) {
        self.notes.remove(root);
        self.selections
            .insert(root.to_path_buf(), selection.clone());
        if let Some(r) = self.repos.iter_mut().find(|r| r.root == root) {
            r.selection = selection;
        }
        self.rebuild(cx);
        self.refresh(cx);
    }

    pub fn click_commit(&mut self, root: &Path, id: &str, shift: bool, cx: &mut Context<Self>) {
        let Some(repo) = self.repos.iter().find(|r| r.root == root) else {
            return;
        };
        let ids: Vec<&str> = repo.commits.iter().map(|c| c.id.as_str()).collect();
        let anchor = self.anchors.get(root).map(String::as_str);
        let selection = commit_selection(&ids, anchor, id, shift);
        if !shift || anchor.is_none() {
            self.anchors.insert(root.to_path_buf(), id.to_owned());
        }
        self.select(root, selection, cx);
    }

    /// Unfolds or folds one file.
    pub fn toggle_file(&mut self, root: &Path, path: &str, cx: &mut Context<Self>) {
        let key = (root.to_path_buf(), path.to_owned());
        if self.unfolded.remove(&key) {
            self.offsets.remove(&key);
            self.last = self.last.take().filter(|last| *last != key);
        } else {
            self.last = Some(key.clone());
            self.unfolded.insert(key);
        }
        self.rebuild(cx);
        self.refresh(cx);
    }

    /// Folds or unfolds one folder of a repository.
    pub fn toggle_folder(&mut self, root: &Path, folder: &str, cx: &mut Context<Self>) {
        let key = (root.to_path_buf(), folder.to_owned());
        if !self.folded.remove(&key) {
            self.folded.insert(key);
        }
        self.rebuild(cx);
    }

    /// Shows one file of the selected range in a tab.
    pub fn open_tab(&mut self, root: &Path, path: &str, cx: &mut Context<Self>) -> bool {
        let Some(repo) = self
            .repos
            .iter()
            .find(|r| r.root == root && r.files.iter().any(|f| f.change.path == path))
        else {
            return false;
        };
        let target = DiffTarget::range(
            repo.root.to_string_lossy(),
            path,
            repo.ends.from.clone(),
            repo.ends.to.clone(),
        );
        self.area.update(cx, |a, acx| {
            a.open_diff_tab(target, acx);
        });
        true
    }

    #[cfg(test)]
    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    #[cfg(test)]
    pub fn advance(&self) -> f32 {
        self.advance
    }

    #[cfg(test)]
    pub fn rows_of(&self, root: &Path, path: &str) -> usize {
        let of = |r: usize, f: usize| {
            self.repos[r].root == root && self.repos[r].files[f].change.path == path
        };
        self.rows
            .iter()
            .filter(|row| matches!(row, Row::Diff(r, f, ..) if of(*r, *f)))
            .count()
    }

    #[cfg(test)]
    pub fn line_centre(&self, root: &Path, path: &str) -> Option<gpui::Point<Pixels>> {
        let ix = self.rows.iter().position(|row| {
            matches!(row, Row::Diff(r, f, ..)
                if self.repos[*r].root == root && self.repos[*r].files[*f].change.path == path)
        })?;
        let bounds = self.bounds?;
        let scrolled = self.scroll.0.borrow().base_handle.offset().y;
        let y = bounds.top() + px(ROW_HEIGHT * (ix as f32 + 0.5)) + scrolled;
        Some(gpui::point(bounds.center().x, y))
    }

    fn reviewer_chosen(&self, cx: &gpui::App) -> bool {
        self.area
            .read(cx)
            .settings()
            .is_some_and(|s| s.reviewer_cli != kiln_core::ReviewerCli::None)
    }

    /// Why a review cannot start, or `None` when it can.
    pub fn review_blocked(&self, cx: &gpui::App) -> Option<String> {
        if !self.reviewer_chosen(cx) {
            return Some("Choose a Reviewer CLI (Codex or Copilot) in Settings to review.".into());
        }
        self.reviewing
            .is_some()
            .then(|| "A review is running.".into())
    }

    /// Runs the reviewer on the repository's selected range in a background terminal; findings
    /// arrive as Decision cards.
    pub fn start_review(&mut self, root: &Path, cx: &mut Context<Self>) {
        if self.review_blocked(cx).is_some() {
            return;
        }
        let area = self.area.read(cx);
        let (Some(settings), Some(view)) = (
            area.settings(),
            self.repos.iter().find(|r| r.root == root).cloned(),
        ) else {
            return;
        };
        let focused = area.focused_tab().map(|t| t.terminal);
        let session =
            diff_poll::review_session(area.sessions(), &view.users, focused, std::process::id())
                .map(|s| s.id.clone());
        let service = area.service().clone();
        let launcher = review::Launcher::current_exe();
        let (ws, dirs) = (self.ws.clone(), self.dirs.clone());
        let root = root.to_path_buf();
        self.reviewing = Some(root.clone());
        self.notes.remove(&root);
        self.pulses.fire("review");
        self.rebuild(cx);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let env = review::Env {
                        dirs,
                        settings,
                        service,
                        launcher: launcher.map_err(|e| e.to_string())?,
                    };
                    diff_poll::run_review(&ws, env, &view, session)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.reviewing = None;
                let note = match result {
                    Ok(note) => (note, false),
                    Err(e) => (format!("Review: {e}"), true),
                };
                this.notes.insert(root, note);
                this.pulses.fire("review");
                this.rebuild(cx);
                this.refresh(cx);
            });
        })
        .detach();
    }

    /// The review's terminal as a tab.
    pub fn show_review_output(&mut self, terminal: u64, cx: &mut Context<Self>) {
        self.area.update(cx, |a, cx| {
            a.show_terminal(TerminalId(terminal), "Review", cx);
        });
    }

    fn render_row(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let base = div()
            .h(px(ROW_HEIGHT))
            .w_full()
            .flex()
            .flex_none()
            .items_center()
            .gap(space::SM)
            .px(space::SM)
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(text::SMALL);
        let muted = theme.muted_foreground;
        let grow = || div().flex_1().min_w_0().truncate();
        let fixed = |t: String| div().flex_none().text_color(muted).child(t);
        let Some(row) = self.rows.get(ix).copied() else {
            return base.into_any_element();
        };
        match row {
            Row::Repo(r) => {
                let repo = &self.repos[r];
                let (a, d) = totals(repo);
                let mut line = base
                    .border_t_1()
                    .border_color(theme.border)
                    .child(div().flex_none().child(name_of(&repo.root)))
                    .child(
                        grow()
                            .text_color(muted)
                            .child(repo.branch.clone().unwrap_or_else(|| "detached".into())),
                    );
                if repo.shared {
                    line = line.child(div().flex_none().text_color(theme.warning).child("shared"));
                }
                line = line.child(stat(Some(a), Some(d), &theme));
                if self.reviewer_chosen(cx) {
                    let root = repo.root.clone();
                    let running = self.reviewing.as_deref() == Some(root.as_path());
                    let blocked = self.review_blocked(cx);
                    line = line.child(
                        div()
                            .relative()
                            .flex_none()
                            .child(
                                Button::new(("review", r))
                                    .xsmall()
                                    .h(HIT_TARGET)
                                    .outline()
                                    .label(if running {
                                        "Reviewing\u{2026}"
                                    } else {
                                        "Review"
                                    })
                                    .disabled(blocked.is_some())
                                    .tooltip(blocked.unwrap_or_else(|| {
                                        "Run the Reviewer CLI on this range; findings become \
                                         Decision cards"
                                            .into()
                                    }))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.start_review(&root, cx);
                                    })),
                            )
                            .children(pulse(
                                "review-pulse",
                                self.pulses.count("review"),
                                theme.success,
                            )),
                    );
                }
                line.into_any_element()
            }
            Row::Review(r) => {
                let repo = &self.repos[r];
                let note = self.notes.get(&repo.root);
                let (message, failed) = match (note, &repo.review) {
                    _ if self.reviewing.as_ref() == Some(&repo.root) => {
                        ("Review running\u{2026}".to_owned(), false)
                    }
                    (Some(note), _) => note.clone(),
                    (None, Some(run)) => (format!("Last review: {}", run.status), false),
                    (None, None) => (String::new(), false),
                };
                let mut line = base.child(
                    grow()
                        .text_color(if failed { theme.danger } else { muted })
                        .child(message),
                );
                if let Some(t) = repo.review.as_ref().and_then(|run| run.terminal) {
                    line = line.child(
                        Button::new(("review-output", r))
                            .xsmall()
                            .h(HIT_TARGET)
                            .ghost()
                            .label("Output")
                            .tooltip("Show reviewer output")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.show_review_output(t, cx);
                            })),
                    );
                }
                line.into_any_element()
            }
            Row::Mode(r) => {
                let repo = &self.repos[r];
                let button = |id: &'static str, label: &'static str, selection: Selection| {
                    let root = repo.root.clone();
                    Button::new((id, r))
                        .xsmall()
                        .h(HIT_TARGET)
                        .ghost()
                        .label(label)
                        .selected(repo.selection == selection)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.select(&root, selection.clone(), cx);
                        }))
                };
                let uncommitted = button("uncommitted", "Uncommitted", Selection::Uncommitted);
                let all = button("all", "All", Selection::All);
                let against = repo.base.as_deref().map_or_else(
                    || "no base branch".to_owned(),
                    |b| {
                        let name = b
                            .trim_start_matches("refs/heads/")
                            .trim_start_matches("refs/remotes/");
                        format!("{} commits, base {name}", repo.commits.len())
                    },
                );
                base.child(uncommitted)
                    .child(all)
                    .child(grow().text_color(muted).child(against))
                    .into_any_element()
            }
            Row::Commit(r, c) => {
                let repo = &self.repos[r];
                let commit = &repo.commits[c];
                let (root, id) = (repo.root.clone(), commit.id.clone());
                base.id(("commit", ix))
                    .pl(space::LG)
                    .cursor_pointer()
                    .when(selected_commit(repo, c), |d| d.bg(theme.list_active))
                    .hover(|s| s.bg(theme.list_hover))
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        this.click_commit(&root, &id, ev.modifiers().shift, cx);
                    }))
                    .child(fixed(commit.short.clone()).font_family(theme.mono_font_family.clone()))
                    .child(grow().child(commit.subject.clone()))
                    .child(stat(Some(commit.added), Some(commit.removed), &theme))
                    .into_any_element()
            }
            Row::MoreCommits(r) => {
                let repo = &self.repos[r];
                let root = repo.root.clone();
                base.id(("more-commits", ix))
                    .pl(space::LG)
                    .cursor_pointer()
                    .text_color(theme.primary)
                    .hover(|s| s.bg(theme.list_hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.all_commits.insert(root.clone());
                        this.rebuild(cx);
                    }))
                    .child(format!(
                        "Show {} more commits",
                        repo.commits.len() - COMMITS_SHOWN
                    ))
                    .into_any_element()
            }
            Row::Clean(r) => {
                let what = match self.repos[r].selection {
                    Selection::Uncommitted => "No uncommitted changes",
                    _ => "No changes",
                };
                base.text_color(muted).child(what).into_any_element()
            }
            Row::Folder(r, f) => {
                let repo = &self.repos[r];
                let folder = folder_of(&repo.files[f].change.path).to_owned();
                let open = !self.folded.contains(&(repo.root.clone(), folder.clone()));
                let root = repo.root.clone();
                let name = format!("{folder}/");
                base.id(("folder", ix))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.list_hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.toggle_folder(&root, &folder, cx);
                    }))
                    .child(IconSwap::new(
                        ("folder-chevron", ix),
                        if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        },
                    ))
                    .child(
                        grow()
                            .text_color(muted)
                            .font_family(theme.mono_font_family.clone())
                            .text_size(text::CAPTION)
                            .child(name),
                    )
                    .into_any_element()
            }
            Row::File(r, f) => {
                let repo = &self.repos[r];
                let change = &repo.files[f].change;
                let colour = match change.status {
                    'A' => theme.success,
                    'D' => theme.danger,
                    'R' => theme.warning,
                    _ => theme.foreground,
                };
                let folder = folder_of(&change.path);
                let short = in_folder(&change.path, folder);
                let name = match &change.old_path {
                    Some(old) => format!("{} \u{2192} {short}", in_folder(old, folder)),
                    None => short.to_owned(),
                };
                let open = self
                    .unfolded
                    .contains(&(repo.root.clone(), change.path.clone()));
                let (root, path) = (repo.root.clone(), change.path.clone());
                let (tab_root, tab_path) = (root.clone(), path.clone());
                let also = self.also(repo, &change.path, cx);
                base.id(("file", ix))
                    .when(!folder.is_empty(), |d| d.pl(space::LG))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.list_hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.toggle_file(&root, &path, cx);
                    }))
                    .child(IconSwap::new(
                        ("chevron", ix),
                        if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        },
                    ))
                    .child(
                        div()
                            .flex_none()
                            .w(px(10.0))
                            .text_color(colour)
                            .child(change.status.to_string()),
                    )
                    .child(
                        grow()
                            .font_family(theme.mono_font_family.clone())
                            .text_size(text::CAPTION)
                            .child(name),
                    )
                    .children(also.map(|words| {
                        div()
                            .min_w_0()
                            .max_w(relative(0.4))
                            .truncate()
                            .text_size(text::CAPTION)
                            .text_color(muted)
                            .child(words)
                    }))
                    .child(stat(change.added, change.removed, &theme))
                    .child(
                        Button::new(("open-tab", ix))
                            .xsmall()
                            .h(HIT_TARGET)
                            .w(HIT_TARGET)
                            .ghost()
                            .icon(IconName::ExternalLink)
                            .tooltip("Open in a tab")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.open_tab(&tab_root, &tab_path, cx);
                            })),
                    )
                    .into_any_element()
            }
            Row::Diff(r, f, line, part) => {
                let repo = &self.repos[r];
                let path = &repo.files[f].change.path;
                let patch = repo.patches.get(path).and_then(|p| p.as_ref().ok());
                let Some(patch) = patch else {
                    return base.into_any_element();
                };
                let key = (repo.root.clone(), path.clone());
                let cut = LineCut {
                    shift: self.offset(&key.0, &key.1),
                    part: part.map(|(start, end)| start..end),
                };
                let painted = patch_row(("unfolded", ix), patch, line, ROW_HEIGHT, &theme, &cut);
                let clicked = key.clone();
                div()
                    .id(("cut", ix))
                    .w_full()
                    .h(px(ROW_HEIGHT))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, _| {
                            this.last = Some(clicked.clone());
                        }),
                    )
                    .on_scroll(cx.listener(move |this, e: &ScrollEvent, _, cx| {
                        this.wheel(&key, e, cx);
                    }))
                    .child(painted)
                    .into_any_element()
            }
            Row::DiffNote(r, f, note) => {
                let repo = &self.repos[r];
                let path = repo.files[f].change.path.clone();
                let message = match note {
                    DiffNote::Loading => "Loading\u{2026}".to_owned(),
                    DiffNote::Failed => repo
                        .patches
                        .get(&path)
                        .and_then(|p| p.as_ref().err().cloned())
                        .unwrap_or_default(),
                    DiffNote::NoText => "No textual changes to show.".to_owned(),
                    DiffNote::More => "More lines: open in a tab".to_owned(),
                };
                let root = repo.root.clone();
                let line = base.pl(space::LG).text_color(muted).child(message);
                match note {
                    DiffNote::More => line
                        .id(("diff-more", ix))
                        .cursor_pointer()
                        .text_color(theme.primary)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_tab(&root, &path, cx);
                        }))
                        .into_any_element(),
                    _ => line.into_any_element(),
                }
            }
        }
    }
}

impl Render for DiffSidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let fonts = window.text_system();
        let mono = fonts.resolve_font(&font(theme.mono_font_family.clone()));
        let advance = fonts
            .ch_advance(mono, rems(0.75).to_pixels(window.rem_size()))
            .map_or(CHAR_W, f32::from);
        if self.advance != advance {
            self.advance = advance;
            self.rebuild_rows();
        }
        let view = cx.entity();
        let known = self.bounds;
        let measure = canvas(
            move |bounds, _, cx| {
                if known != Some(bounds) {
                    cx.defer(move |cx| {
                        view.update(cx, |v, cx| {
                            let width = v.bounds.map(|b| b.size.width);
                            v.bounds = Some(bounds);
                            if width != Some(bounds.size.width) {
                                v.rebuild(cx);
                            }
                        });
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let note = |t: &'static str| {
            div()
                .p(space::MD)
                .text_size(text::SMALL)
                .text_color(theme.muted_foreground)
                .child(t)
        };
        let body = if !self.loaded {
            busy_after(note("Loading changes\u{2026}"), "diff-sidebar-busy").into_any_element()
        } else if self.repos.is_empty() {
            note(self.empty).into_any_element()
        } else {
            uniform_list(
                "diff-sidebar-rows",
                self.rows.len(),
                cx.processor(|this, range: Range<usize>, _, cx| {
                    range.map(|ix| this.render_row(ix, cx)).collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.scroll)
            .size_full()
            .into_any_element()
        };
        let count = match self.repos.len() {
            0 => String::new(),
            1 => "1 worktree".to_owned(),
            n => format!("{n} worktrees"),
        };
        div()
            .id("diff-panel")
            .key_context("DiffPanel")
            .role(Role::Group)
            .aria_label("Session diff")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(|d| d.border_color(theme.ring))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(space::SM)
                    .px(space::MD)
                    .pt(space::MD)
                    .pb(space::XS)
                    .child(
                        div()
                            .flex_1()
                            .text_size(text::SMALL)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Session diff"),
                    )
                    .child(
                        div()
                            .text_size(text::SMALL)
                            .text_color(theme.muted_foreground)
                            .child(SharedString::from(count)),
                    )
                    .child(
                        Button::new("diff-wrap")
                            .xsmall()
                            .h(HIT_TARGET)
                            .ghost()
                            .label("Wrap")
                            .tooltip("Wrap long lines")
                            .selected(self.wrap)
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_wrap(cx)),
                            ),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(measure)
                    .child(body),
            )
            .child(paint_probe("diff-panel"))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use kiln_core::git::diff::FileChange;
    use kiln_core::repos::{ChangedFile, Commit, Ends};

    fn repo(commits: usize, files: &[&str]) -> RepoView {
        RepoView {
            editors: Default::default(),
            root: PathBuf::from("/r"),
            shared: false,
            users: Vec::new(),
            branch: Some("work".into()),
            base: Some("refs/heads/main".into()),
            commits: (0..commits)
                .map(|i| Commit {
                    id: format!("c{i}"),
                    short: format!("c{i}"),
                    subject: "s".into(),
                    added: 1,
                    removed: 0,
                })
                .collect(),
            selection: Selection::Uncommitted,
            ends: Ends {
                from: "a".into(),
                to: None,
            },
            files: files
                .iter()
                .map(|p| ChangedFile {
                    change: FileChange {
                        path: (*p).into(),
                        old_path: None,
                        status: 'M',
                        added: Some(1),
                        removed: Some(0),
                    },
                    untracked: false,
                })
                .collect(),
            patches: HashMap::new(),
            review: None,
        }
    }

    #[test]
    fn a_click_selects_one_commit_and_shift_click_a_range_either_way() {
        let ids = ["c0", "c1", "c2", "c3"];
        let range = |newest: &str, oldest: &str| Selection::Commits {
            newest: newest.into(),
            oldest: oldest.into(),
        };
        let pick = |anchor, clicked, shift| commit_selection(&ids, anchor, clicked, shift);
        assert_eq!(pick(Some("c1"), "c3", false), range("c3", "c3"));
        assert_eq!(pick(Some("c1"), "c3", true), range("c1", "c3"));
        assert_eq!(pick(Some("c3"), "c1", true), range("c1", "c3"));
        assert_eq!(pick(Some("gone"), "c2", true), range("c2", "c2"));
    }

    #[test]
    fn rows_list_the_selector_commits_and_files_and_cap_a_large_patch() {
        let none = HashSet::new();
        let many = repo(COMMITS_SHOWN + 2, &[]);
        let rows = build_rows(
            &[many],
            &HashSet::new(),
            &HashSet::new(),
            &none,
            None,
            |_| false,
        );
        assert_eq!(
            rows.iter().filter(|r| matches!(r, Row::Commit(..))).count(),
            COMMITS_SHOWN
        );
        assert!(rows.contains(&Row::MoreCommits(0)) && rows.contains(&Row::Clean(0)));

        let mut big = repo(0, &["a", "b"]);
        let body = "+x\n".repeat(PATCH_CAP * 2);
        let text = format!("--- a/b\n+++ b/b\n@@ -0,0 +1,{} @@\n{body}", PATCH_CAP * 2);
        big.patches.insert("b".into(), Ok(patch::parse(&text)));
        let open: HashSet<_> = ["a", "b"]
            .iter()
            .map(|p| (PathBuf::from("/r"), (*p).to_owned()))
            .collect();
        let rows = build_rows(&[big], &open, &HashSet::new(), &none, None, |_| true);
        assert_eq!(
            rows[..5],
            [
                Row::Repo(0),
                Row::Review(0),
                Row::Mode(0),
                Row::File(0, 0),
                Row::DiffNote(0, 0, DiffNote::Loading),
            ]
        );
        assert_eq!(
            rows.iter().filter(|r| matches!(r, Row::Diff(..))).count(),
            PATCH_CAP
        );
        assert_eq!(rows.last(), Some(&Row::DiffNote(0, 1, DiffNote::More)));
    }

    #[test]
    fn files_group_by_folder_under_the_commits_and_fold_alone() {
        let files = ["a/b/deep", "a/near", "top"];
        let none = HashSet::new();
        let rows = |folded: &HashSet<(PathBuf, String)>| {
            let repos = [repo(1, &files)];
            build_rows(
                &repos,
                &HashSet::new(),
                folded,
                &HashSet::new(),
                None,
                |_| false,
            )
        };
        let top = [
            Row::Repo(0),
            Row::Mode(0),
            Row::Commit(0, 0),
            Row::File(0, 2),
        ];
        let all = rows(&none);
        assert_eq!(all[..4], top);
        assert_eq!(
            all[4..],
            [
                Row::Folder(0, 1),
                Row::File(0, 1),
                Row::Folder(0, 0),
                Row::File(0, 0),
            ]
        );
        let folded = HashSet::from([(PathBuf::from("/r"), "a".to_owned())]);
        assert_eq!(
            rows(&folded)[4..],
            [Row::Folder(0, 1), Row::Folder(0, 0), Row::File(0, 0)]
        );
        assert_eq!(folder_of("a/b/deep"), "a/b");
        assert_eq!(in_folder("a/b/deep", "a/b"), "deep");
        assert_eq!(in_folder("old/name", "a"), "old/name");
    }

    #[test]
    fn wrap_cuts_a_line_into_whole_rows() {
        let long = "a".repeat(2000);
        let ranges = wrap_ranges(&long, 80);
        assert_eq!(ranges.len(), 25);
        assert!(ranges.iter().all(|r| r.len() == 80));
        assert_eq!(wrap_ranges("ab漢字cd", 4), [0..5, 5..10]);
        assert_eq!(wrap_ranges("", 80), std::slice::from_ref(&(0..0)));
        assert_eq!(wrap_ranges("漢", 1), std::slice::from_ref(&(0..3)));
    }

    #[test]
    fn the_sideways_limit_is_the_longest_line() {
        assert!((max_shift(2000, 7.2, 400.0) - 14014.4).abs() < 0.1);
        assert_eq!(max_shift(10, 7.2, 400.0), 0.0);
    }
}
