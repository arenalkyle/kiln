//! The diff tab (7.2): one file's unified patch beside the terminals, with line numbers, +/-
//! colouring, hunk headers and unchanged context collapsed behind "expand". The patch is loaded
//! off the UI thread, parsed and turned into rows by `kiln-core` ([`kiln_core::git::patch`]);
//! only the visible rows are painted, so a patch of tens of thousands of lines scrolls smoothly.
//! A patch that is "so far" (a running Session) reloads every few seconds while the tab shows.
//! It shows in one column or two (39.2), a choice all diff tabs share. A line is selected by a
//! press, a drag or Shift+press on one side, copied with Ctrl/Cmd+C and opened by a double press.

use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, ClickEvent, ClipboardItem, Context, FocusHandle, Focusable, Global, Hsla,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Render,
    ScrollEvent, SharedString, UniformListScrollHandle, WeakEntity, Window, canvas, div,
    pattern_slash, prelude::*, px, uniform_list,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{ActiveTheme, Selectable, Sizable, Theme};
use kiln_core::git::overview::{PatchLoad, load_patch, load_range_patch};
use kiln_core::git::patch::{self, FilePatch, GapId, LineKind, Row, Side, SplitRow};
use kiln_core::index::Index;
use kiln_core::layout::DiffTarget;
use kiln_core::ui_state::{load_split_diff, save_split_diff};
use kiln_core::{Dirs, Workspace};

use crate::motion::busy_after;
use crate::terminal_area::TerminalArea;
use crate::terminal_view::OpenPath;
use crate::tokens::{HIT_TARGET, space, text};
use crate::ui::paint_probe;

const ROW_HEIGHT: f32 = 20.0;
/// A "so far" patch reloads this often while its tab is painted.
pub const LIVE_REFRESH: Duration = Duration::from_secs(5);
/// Width of one monospace character at the diff's text size.
pub(crate) const CHAR_W: f32 = 7.2;
/// A narrower diff tab shows one column whatever was chosen.
pub const SPLIT_MIN_WIDTH: f32 = 700.0;

/// The choice of columns, for every diff tab.
struct SplitDiff(bool);

impl Global for SplitDiff {}

/// Selected rows of the shown view; `side` is `None` in one column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LineSelection {
    side: Option<Side>,
    anchor: usize,
    head: usize,
}

impl LineSelection {
    fn holds(&self, side: Option<Side>, ix: usize) -> bool {
        self.side == side && (self.anchor.min(self.head)..=self.anchor.max(self.head)).contains(&ix)
    }
}

/// A line's text as painted.
pub(crate) fn shown_text(line: &patch::PatchLine) -> String {
    if line.kind == LineKind::NoNewline {
        "No newline at end of file".to_owned()
    } else {
        line.text.replace('\t', "    ")
    }
}

pub(crate) fn num_width(patch: &FilePatch) -> Pixels {
    px(CHAR_W * patch::number_width(patch) as f32 + 10.0)
}

fn marker_of(kind: LineKind, theme: &Theme) -> (Option<Hsla>, &'static str, Hsla) {
    match kind {
        LineKind::Added => (Some(theme.success.opacity(0.18)), "+", theme.success),
        LineKind::Removed => (Some(theme.danger.opacity(0.18)), "-", theme.danger),
        LineKind::Context => (None, " ", theme.foreground),
        LineKind::NoNewline => (None, "\\", theme.muted_foreground),
    }
}

/// A patch that is loaded and ready to paint.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub patch: FilePatch,
    pub live: bool,
    pub sizes: (Option<u64>, Option<u64>),
    pub repo: String,
    pub file: String,
}

#[derive(Debug, Clone)]
pub enum ViewState {
    Loading,
    Ready(Box<Loaded>),
    Unavailable(String),
}

#[derive(Debug, Clone, Default)]
pub(crate) struct LineCut {
    pub shift: f32,
    pub part: Option<Range<usize>>,
}

/// One painted row of a patch, shared with the diff sidebar's unfolded files.
pub(crate) fn patch_row(
    id: (&'static str, usize),
    patch: &FilePatch,
    row: Row,
    height: f32,
    theme: &Theme,
    cut: &LineCut,
) -> AnyElement {
    let base = div()
        .h(px(height))
        .w_full()
        .flex()
        .flex_none()
        .items_center()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_xs()
        .font_family(theme.mono_font_family.clone());
    let num_w = num_width(patch);
    match row {
        Row::Hunk { hunk } => base
            .px_2()
            .bg(theme.secondary)
            .text_color(theme.muted_foreground)
            .child(patch.hunks[hunk].header.clone())
            .into_any_element(),
        Row::Gap { hidden, .. } => base
            .id(id)
            .px_2()
            .bg(theme.secondary.opacity(0.5))
            .text_color(theme.primary)
            .hover(|s| s.bg(theme.list_hover))
            .child(format!("\u{22EF} {hidden} unchanged lines  (expand)"))
            .into_any_element(),
        Row::Line { hunk, line } => {
            let l = &patch.hunks[hunk].lines[line];
            let (bg, marker, color) = marker_of(l.kind, theme);
            let num = |n: Option<u32>| {
                div()
                    .flex_none()
                    .w(num_w)
                    .pr_1()
                    .text_right()
                    .text_color(theme.muted_foreground)
                    .child(n.map_or_else(String::new, |n| n.to_string()))
            };
            let mut text = shown_text(l);
            let mut first = true;
            if let Some(part) = &cut.part {
                first = part.start == 0;
                text = text.get(part.clone()).unwrap_or_default().to_owned();
            }
            let mut row = base;
            if let Some(bg) = bg {
                row = row.bg(bg);
            }
            row.child(num(l.old_no.filter(|_| first)))
                .child(num(l.new_no.filter(|_| first)))
                .child(
                    div()
                        .flex_none()
                        .w(px(CHAR_W * 2.0))
                        .text_color(color)
                        .child(if first { marker } else { "" }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_color(color)
                        .child(div().relative().left(px(-cut.shift)).child(text)),
                )
                .into_any_element()
        }
    }
}

/// One column of a two column row: its line's number, marker and text, shifted `offset` to the
/// left; hatched when the side has no line.
fn split_cell(
    patch: &FilePatch,
    line: Option<(usize, usize)>,
    side: Side,
    offset: f32,
    theme: &Theme,
) -> gpui::Div {
    let cell = div()
        .relative()
        .flex()
        .flex_1()
        .h_full()
        .min_w_0()
        .items_center()
        .overflow_hidden();
    let Some((hunk, line)) = line else {
        return cell.bg(pattern_slash(theme.border, 1.5, 6.0));
    };
    let l = &patch.hunks[hunk].lines[line];
    let (bg, marker, color) = marker_of(l.kind, theme);
    let no = match side {
        Side::Left => l.old_no,
        Side::Right => l.new_no,
    };
    cell.when_some(bg, |d, bg| d.bg(bg))
        .child(
            div()
                .flex_none()
                .w(num_width(patch))
                .pr_1()
                .text_right()
                .text_color(theme.muted_foreground)
                .child(no.map_or_else(String::new, |n| n.to_string())),
        )
        .child(
            div()
                .flex_none()
                .w(px(CHAR_W * 2.0))
                .text_color(color)
                .child(marker),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .child(div().ml(px(-offset)).text_color(color).child(shown_text(l))),
        )
}

pub struct DiffView {
    target: DiffTarget,
    ws: Option<Workspace>,
    dirs: Dirs,
    area: WeakEntity<TerminalArea>,
    state: ViewState,
    rows: Vec<Row>,
    split_rows: Vec<SplitRow>,
    /// Characters of the longest line, for the sideways scroll of two columns.
    longest: usize,
    /// How far both columns are scrolled sideways.
    offset: f32,
    /// The tab's width once painted.
    width: Option<f32>,
    selection: Option<LineSelection>,
    expanded: HashSet<GapId>,
    scroll: UniformListScrollHandle,
    loading: bool,
    loaded_at: Option<Instant>,
    painted_at: Option<Instant>,
    notice: Option<String>,
    focus: FocusHandle,
}

/// At `if let Some(load) = …`: A repository diff needs git only, not the Session index.
fn load(ws: &Workspace, dirs: &Dirs, target: &DiffTarget) -> Result<PatchLoad, String> {
    if let Some(load) = load_range_patch(target).map_err(|e| e.to_string())? {
        return Ok(load);
    }
    let index = Index::open(ws, dirs).map_err(|e| e.to_string())?;
    load_patch(&index, target).map_err(|e| e.to_string())
}

impl DiffView {
    /// At `this.selection = None;`: Row numbers differ between the views.
    pub fn new(
        target: DiffTarget,
        ws: Option<Workspace>,
        dirs: Dirs,
        area: WeakEntity<TerminalArea>,
        cx: &mut Context<Self>,
    ) -> Self {
        if !cx.has_global::<SplitDiff>() {
            let split = load_split_diff(&dirs);
            cx.set_global(SplitDiff(split));
        }
        cx.observe_global::<SplitDiff>(|this, cx| {
            this.selection = None;
            cx.notify();
        })
        .detach();
        let mut this = Self {
            target,
            ws,
            dirs,
            area,
            state: ViewState::Loading,
            rows: Vec::new(),
            split_rows: Vec::new(),
            longest: 0,
            offset: 0.0,
            width: None,
            selection: None,
            expanded: HashSet::new(),
            scroll: UniformListScrollHandle::new(),
            loading: false,
            loaded_at: None,
            painted_at: None,
            notice: None,
            focus: cx.focus_handle(),
        };
        this.reload(cx);
        this.start_polling(cx);
        this
    }

    pub fn state(&self) -> &ViewState {
        &self.state
    }

    /// The parsed patch once loaded.
    pub fn patch_model(&self) -> Option<&FilePatch> {
        match &self.state {
            ViewState::Ready(l) => Some(&l.patch),
            _ => None,
        }
    }

    /// Loads the patch again on a background thread.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        let Some(ws) = self.ws.clone() else {
            self.state = ViewState::Unavailable("no Workspace is open".into());
            return;
        };
        self.loading = true;
        let (dirs, target) = (self.dirs.clone(), self.target.clone());
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { load(&ws, &dirs, &target) })
                .await;
            let _ = this.update(cx, |this, cx| this.apply(result, cx));
        })
        .detach();
    }

    /// At `if self.selected_text() != selected`: The same rows may hold other lines after a reload.
    fn apply(&mut self, result: Result<PatchLoad, String>, cx: &mut Context<Self>) {
        self.loading = false;
        self.loaded_at = Some(Instant::now());
        let selected = self.selected_text();
        self.state = match result {
            Ok(PatchLoad::Patch {
                patch,
                live,
                sizes,
                repo,
                file,
            }) => ViewState::Ready(Box::new(Loaded {
                patch,
                live,
                sizes,
                repo,
                file,
            })),
            Ok(PatchLoad::Unavailable(why)) => ViewState::Unavailable(why),
            Err(e) => ViewState::Unavailable(e),
        };
        self.rebuild_rows();
        if self.selected_text() != selected {
            self.selection = None;
        }
        cx.notify();
    }

    /// At `if rows != self.rows`: A live reload that changed nothing keeps what is selected.
    fn rebuild_rows(&mut self) {
        let (rows, split_rows, longest) = match &self.state {
            ViewState::Ready(l) => (
                patch::rows(&l.patch, &self.expanded),
                patch::split_rows(&l.patch, &self.expanded),
                l.patch
                    .hunks
                    .iter()
                    .flat_map(|h| &h.lines)
                    .map(|l| shown_text(l).chars().count())
                    .max()
                    .unwrap_or(0),
            ),
            _ => (Vec::new(), Vec::new(), 0),
        };
        if rows != self.rows {
            self.selection = None;
        }
        (self.rows, self.split_rows, self.longest) = (rows, split_rows, longest);
        self.offset = self.offset.min(self.max_offset());
    }

    /// Whether two columns were chosen, for all diff tabs.
    pub fn split_chosen(cx: &gpui::App) -> bool {
        cx.try_global::<SplitDiff>().is_some_and(|s| s.0)
    }

    /// Chosen, and the tab is wide enough.
    pub fn two_columns(&self, cx: &gpui::App) -> bool {
        Self::split_chosen(cx) && !self.narrow()
    }

    fn narrow(&self) -> bool {
        self.width.is_some_and(|w| w < SPLIT_MIN_WIDTH)
    }

    /// Chooses one or two columns and remembers it.
    pub fn set_split(&mut self, split: bool, cx: &mut Context<Self>) {
        if split == Self::split_chosen(cx) {
            return;
        }
        self.notice = save_split_diff(&self.dirs, split)
            .err()
            .map(|e| e.to_string());
        cx.set_global(SplitDiff(split));
        cx.notify();
    }

    fn line_at(&self, side: Option<Side>, ix: usize) -> Option<(usize, usize)> {
        match side {
            None => match *self.rows.get(ix)? {
                Row::Line { hunk, line } => Some((hunk, line)),
                _ => None,
            },
            Some(side) => match *self.split_rows.get(ix)? {
                SplitRow::Pair { hunk, left, right } => match side {
                    Side::Left => left,
                    Side::Right => right,
                }
                .map(|line| (hunk, line)),
                _ => None,
            },
        }
    }

    /// Selects row `ix` on `side`, or with `extend` everything up to it from the anchor.
    pub fn select_line(
        &mut self,
        side: Option<Side>,
        ix: usize,
        extend: bool,
        cx: &mut Context<Self>,
    ) {
        let anchor = match self.selection {
            Some(s) if extend && s.side == side => s.anchor,
            _ => ix,
        };
        let selection = Some(LineSelection {
            side,
            anchor,
            head: ix,
        });
        if selection != self.selection {
            self.selection = selection;
            cx.notify();
        }
    }

    /// The selected lines' text, without markers.
    pub fn selected_text(&self) -> Option<String> {
        let s = self.selection?;
        let patch = self.patch_model()?;
        let lines: Vec<&str> = (s.anchor.min(s.head)..=s.anchor.max(s.head))
            .filter_map(|ix| self.line_at(s.side, ix))
            .map(|(h, l)| &patch.hunks[h].lines[l])
            .filter(|l| l.kind != LineKind::NoNewline)
            .map(|l| l.text.as_str())
            .collect();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    /// Opens the file at the line of row `ix` on `side`.
    pub fn open_line(&mut self, side: Option<Side>, ix: usize, cx: &mut Context<Self>) {
        let (Some((hunk, line)), Some(path), Some(patch)) =
            (self.line_at(side, ix), self.file_path(), self.patch_model())
        else {
            return;
        };
        let target = OpenPath {
            path,
            line: Some(patch::open_line(patch, hunk, line)),
            column: None,
        };
        let result = self.area.update(cx, |a, acx| a.open_at(&target, acx));
        self.notice = result.err().map(|e| e.to_string());
        cx.notify();
    }

    fn key_down(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        if k.modifiers.secondary(cx)
            && k.key == "c"
            && let Some(text) = self.selected_text()
        {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            cx.stop_propagation();
        }
    }

    /// How far sideways the longest line needs; nothing before the tab was painted.
    fn max_offset(&self) -> f32 {
        let (Some(width), Some(patch)) = (self.width, self.patch_model()) else {
            return 0.0;
        };
        let column = width / 2.0 - f32::from(num_width(patch)) - CHAR_W * 2.0;
        (CHAR_W * (self.longest + 2) as f32 - column).max(0.0)
    }

    /// Scrolls both columns sideways, as far as the longest line needs.
    fn scroll_sideways(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let dx = f32::from(e.delta.pixel_delta(px(ROW_HEIGHT)).x);
        let offset = (self.offset - dx).clamp(0.0, self.max_offset());
        if offset != self.offset {
            self.offset = offset;
            cx.notify();
        }
    }

    /// Makes `el` select row `ix` of `side` when pressed or dragged over, open it when pressed
    /// twice, and paints the selection over it.
    fn selectable(
        &self,
        el: gpui::Div,
        id: (&'static str, usize),
        side: Option<Side>,
        ix: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.selection.is_some_and(|s| s.holds(side, ix));
        el.id(id)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    if e.click_count == 2 {
                        this.open_line(side, ix, cx);
                    } else {
                        this.select_line(side, ix, e.modifiers.shift, cx);
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left)
                    && this.selection.is_some_and(|s| s.side == side)
                {
                    this.select_line(side, ix, true, cx);
                }
            }))
            .when(selected, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(cx.theme().primary.opacity(0.2)),
                )
            })
            .into_any_element()
    }

    /// Shows the lines behind a collapsed gap.
    pub fn expand(&mut self, gap: GapId, cx: &mut Context<Self>) {
        if self.expanded.insert(gap) {
            self.rebuild_rows();
            cx.notify();
        }
    }

    fn start_polling(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let due = this.update(cx, |v, cx| {
                    let shown = v
                        .painted_at
                        .is_some_and(|t| t.elapsed() < Duration::from_secs(3));
                    let live = matches!(&v.state, ViewState::Ready(l) if l.live);
                    let old = v.loaded_at.is_none_or(|t| t.elapsed() >= LIVE_REFRESH);
                    if shown && live && old {
                        v.reload(cx);
                    }
                });
                if due.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Absolute path of the file in the working tree.
    pub fn file_path(&self) -> Option<PathBuf> {
        match &self.state {
            ViewState::Ready(l) => Some(PathBuf::from(&l.repo).join(&l.file)),
            _ => None,
        }
    }

    fn open_file(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.file_path() else { return };
        let result = self
            .area
            .update(cx, |a, acx| a.open_file(&path, acx))
            .unwrap_or_else(|e| Err(e.to_string()));
        self.notice = result.err();
        cx.notify();
    }

    /// At `let row = if self.two_columns(cx)`: The list may still hold the count of the view before
    /// a switch.
    ///
    /// At `Row::Gap { hunk, line, .. } => div()`: The target reaches over the plain lines around
    /// the row.
    fn render_row(&self, ix: usize, loaded: &Loaded, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let row = if self.two_columns(cx) {
            match self.split_rows.get(ix) {
                Some(&SplitRow::Pair { hunk, left, right }) => {
                    return self.render_pair(ix, loaded, hunk, left, right, cx);
                }
                Some(&SplitRow::Hunk { hunk }) => Row::Hunk { hunk },
                Some(&SplitRow::Gap { hunk, line, hidden }) => Row::Gap { hunk, line, hidden },
                None => return div().into_any_element(),
            }
        } else {
            match self.rows.get(ix) {
                Some(&row) => row,
                None => return div().into_any_element(),
            }
        };
        match row {
            Row::Gap { hunk, line, .. } => div()
                .relative()
                .child(patch_row(
                    ("gap", ix),
                    &loaded.patch,
                    row,
                    ROW_HEIGHT,
                    &theme,
                    &LineCut::default(),
                ))
                .child(
                    div()
                        .id(("expand", ix))
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px((ROW_HEIGHT - f32::from(HIT_TARGET)) / 2.0))
                        .h(HIT_TARGET)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.expand((hunk, line), cx);
                        })),
                )
                .into_any_element(),
            Row::Line { .. } => {
                let line = div().relative().w_full().child(patch_row(
                    ("row", ix),
                    &loaded.patch,
                    row,
                    ROW_HEIGHT,
                    &theme,
                    &LineCut::default(),
                ));
                self.selectable(line, ("line", ix), None, ix, cx)
            }
            Row::Hunk { .. } => patch_row(
                ("row", ix),
                &loaded.patch,
                row,
                ROW_HEIGHT,
                &theme,
                &LineCut::default(),
            ),
        }
    }

    fn render_pair(
        &self,
        ix: usize,
        loaded: &Loaded,
        hunk: usize,
        left: Option<usize>,
        right: Option<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let mut cell = |line: Option<usize>, side: Side, name: &'static str| {
            let cell = split_cell(
                &loaded.patch,
                line.map(|l| (hunk, l)),
                side,
                self.offset,
                &theme,
            );
            self.selectable(cell, (name, ix), Some(side), ix, cx)
        };
        let left = cell(left, Side::Left, "left");
        let right = cell(right, Side::Right, "right");
        div()
            .h(px(ROW_HEIGHT))
            .w_full()
            .flex()
            .whitespace_nowrap()
            .text_xs()
            .font_family(theme.mono_font_family.clone())
            .child(left)
            .child(div().flex_none().w(px(1.0)).h_full().bg(theme.border))
            .child(right)
            .into_any_element()
    }

    /// At `list.style().restrict_scroll_to_axis = Some(true);`: A sideways wheel moves the text,
    /// not the list.
    fn render_body(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let note = |text: String| {
            div()
                .p_3()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(text)
                .into_any_element()
        };
        let loaded = match &self.state {
            ViewState::Loading => {
                return busy_after(
                    div()
                        .p(space::MD)
                        .text_size(text::SMALL)
                        .text_color(theme.muted_foreground)
                        .child("Loading the diff..."),
                    "diff-busy",
                )
                .into_any_element();
            }
            ViewState::Unavailable(why) => return note(why.clone()),
            ViewState::Ready(l) => l.clone(),
        };
        if loaded.patch.binary {
            return note(patch::binary_note(loaded.sizes.0, loaded.sizes.1));
        }
        if loaded.patch.hunks.is_empty() {
            let text = if loaded.patch.renamed {
                "Renamed without changes."
            } else {
                "No textual changes (a mode change, perhaps)."
            };
            return note(text.into());
        }
        let split = self.two_columns(cx);
        let count = if split {
            self.split_rows.len()
        } else {
            self.rows.len()
        };
        let mut list = uniform_list(
            "diff-rows",
            count,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                range
                    .map(|ix| this.render_row(ix, &loaded, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full();
        if !split {
            return list.into_any_element();
        }
        list.style().restrict_scroll_to_axis = Some(true);
        div()
            .size_full()
            .on_scroll(cx.listener(Self::scroll_sideways))
            .child(list)
            .into_any_element()
    }
}

impl Focusable for DiffView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DiffView {
    /// At `let measure = canvas`: The width decides between one column and two.
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.painted_at = Some(Instant::now());
        let theme = cx.theme().clone();
        let (path, counts, live) = match &self.state {
            ViewState::Ready(l) => {
                let (a, r) = l.patch.counts();
                (l.file.clone(), format!("+{a} \u{2212}{r}"), l.live)
            }
            _ => (self.target.file.clone(), String::new(), false),
        };
        let mut head = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(theme.border)
            .child(div().flex_1().min_w_0().truncate().text_sm().child(path))
            .child(
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(counts),
            );
        if live {
            head = head.child(
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(theme.warning)
                    .child("so far (live)"),
            );
            head = head.child(
                Button::new("diff-refresh")
                    .small()
                    .h(HIT_TARGET)
                    .ghost()
                    .label("Refresh")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.reload(cx))),
            );
        }
        if self.narrow() && Self::split_chosen(cx) {
            head = head.child(
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(format!("under {SPLIT_MIN_WIDTH:.0} px: one column")),
            );
        }
        let split = Self::split_chosen(cx);
        let choice = |id: &'static str, label: &'static str, value: bool| {
            Button::new(id)
                .small()
                .h(HIT_TARGET)
                .ghost()
                .label(label)
                .selected(split == value)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_split(value, cx)))
        };
        head = head.child(
            div()
                .flex()
                .flex_none()
                .child(choice("diff-one-column", "One column", false))
                .child(choice("diff-two-columns", "Two columns", true)),
        );
        head = head.child(
            Button::new("diff-open-file")
                .small()
                .h(HIT_TARGET)
                .ghost()
                .label("Open file")
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open_file(cx))),
        );
        let body = self.render_body(cx);
        let view = cx.entity();
        let known = self.width;
        let measure = canvas(
            move |bounds, _, cx| {
                let width = f32::from(bounds.size.width);
                if known != Some(width) {
                    cx.defer(move |cx| {
                        view.update(cx, |v, cx| {
                            v.width = Some(width);
                            v.offset = 0.0;
                            cx.notify();
                        });
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        div()
            .id(SharedString::from(format!(
                "diffview-{}",
                self.target.title()
            )))
            .key_context("DiffView")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(measure)
            .child(head)
            .children(self.notice.clone().map(|e| {
                div()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .text_color(theme.danger)
                    .child(e)
            }))
            .child(div().flex_1().min_h_0().child(body))
            .child(paint_probe("diff"))
    }
}
