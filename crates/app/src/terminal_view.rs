//! GPUI view onto a terminal in `kiln-core`'s service. Owns only view state (sub-line scroll,
//! focus, layout metrics); the pty and emulator live in core.
//!
//! Tab and Shift+Tab are bound so that the window's focus navigation does not take them.

use std::cell::{Cell, RefCell};
use std::io::Cursor;
use std::mem;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{
    AnyElement, App, Bounds, ClipboardEntry, ClipboardItem, Context, CursorStyle, DispatchPhase,
    ElementId, ElementInputHandler, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    FontStyle, FontWeight, Global, Hsla, Image, ImageFormat, KeyDownEvent, ModifiersChangedEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Role, ScrollEvent,
    SharedString, StrikethroughStyle, Task, TextAlign, TextRun, UTF16Selection, UnderlineStyle,
    WeakEntity, Window, actions, anchored, canvas, deferred, div, fill, font, point, prelude::*,
    px, size,
};
use gpui_base::{Transition, transition};
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme, Icon, IconName};
use kiln_core::pasted;
use kiln_core::pathref;
use kiln_core::settings::{
    DEFAULT_TERMINAL_FONT_SIZE, TERMINAL_FONT_SIZE_MAX, TERMINAL_FONT_SIZE_MIN,
};
use kiln_core::terminal::colors::Palette;
use kiln_core::terminal::find::Mark;
use kiln_core::terminal::fold::{self, FoldRow};
use kiln_core::terminal::fold_box;
use kiln_core::terminal::keys::{
    ClipKey, KeyContext, KeyMods, clipboard_key, ctrl_key_shows_bottom, delete_line_key,
    encode_terminal_key, is_zsh, line_key, types_text,
};
use kiln_core::terminal::linktext::{CharCell, LineAt, line_at};
use kiln_core::terminal::mouse::{self, Cell as MCell, MouseAction, MouseButtonKind, MouseMods};
use kiln_core::terminal::prompt_box;
use kiln_core::terminal::row_map::RowMap;
use kiln_core::terminal::scroll::{
    RelativeDrag, RelativeThumb, Thumb, WheelOutcome, WheelRouter, wheel_reports,
};
use kiln_core::terminal::select::{SelectAt, SelectBy};
use kiln_core::terminal::snapshot::{Snapshot, snapshot, snapshot_live};
use kiln_core::terminal::type_path::type_paths;
use kiln_core::terminal::{
    CursorShape, GridSize, Rgb, TermMode, TermModel, TerminalHandle, default_shell,
};

use crate::find_bar::{Find, FindBar};
use crate::motion;
use crate::tokens::{HIT_TARGET, motion::NORMAL, radius, space, term, text};

actions!(kiln_terminal, [Paste, SendTab, SendBackTab]);

/// Emitted when something a tab bar shows (title, exit state) changed.
pub struct TerminalChanged;

/// A file to show in a File tab: a path Ctrl+clicked in a terminal, or a document's link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenPath {
    pub path: PathBuf,
    /// 1-based.
    pub line: Option<u32>,
    /// 1-based.
    pub column: Option<u32>,
}

/// The existing file whose path is under the pointer while the open modifier is held.
struct Hover {
    /// The logical line it was found in; the hover ends when the text there changes.
    text: String,
    /// Its characters in `text`.
    start: usize,
    end: usize,
    cells: Vec<CharCell>,
    open: OpenPath,
    /// It was found in the pinned prompt.
    pinned: bool,
}

/// Number of canvas paints so far (used by the smoke test).
pub static PAINTS: AtomicU64 = AtomicU64::new(0);

/// Settings `terminal_font_size` for every terminal. Set by the app at start and on every save.
#[derive(Clone, Copy)]
pub struct TerminalFontSize(pub u32);

impl Global for TerminalFontSize {}

/// The text size of the terminals now, in points, kept within the Settings range.
pub fn font_size(cx: &App) -> f32 {
    cx.try_global::<TerminalFontSize>()
        .map_or(DEFAULT_TERMINAL_FONT_SIZE, |g| g.0)
        .clamp(TERMINAL_FONT_SIZE_MIN, TERMINAL_FONT_SIZE_MAX) as f32
}
/// Rows and columns that fit a view of `width` by `height` pixels.
fn grid_size(width: f32, height: f32, cell_w: f32, cell_h: f32) -> GridSize {
    GridSize {
        cols: (((width - GUTTER) / cell_w) as usize).max(2),
        lines: ((height / cell_h) as usize).max(1),
    }
}

/// The strip right of the grid that holds the scrollbar; all of it takes clicks. Always kept
/// free, so that the program's width does not change when scrollback appears.
pub const GUTTER: f32 = 12.0;
const THUMB_WIDTH: f32 = 6.0;
const MIN_THUMB: f32 = 28.0;
/// Height of the thumb of a full-screen program, which has no position to show.
const RELATIVE_THUMB: f32 = 56.0;

/// A drag in progress: the scrollbar thumb, or a selection.
#[derive(Clone, Copy)]
enum Drag {
    /// Where the pointer holds the thumb, in pixels below its top.
    History(f32),
    Relative(RelativeDrag),
    Select,
    /// A box's lower edge, and the pane row it was pressed on.
    Edge(fold_box::EdgeDrag, i32),
}

/// Claude's prompt drawn over the bottom of a view that is scrolled up.
struct Pinned {
    /// The rows of the live screen that are shown.
    live: Range<usize>,
    /// The row of the pane the first of them is drawn on.
    top: usize,
    /// How far the view is scrolled.
    offset: usize,
}

impl Pinned {
    fn in_model(m: &TermModel, frac: f32) -> Option<Self> {
        let offset = m.display_offset();
        if offset == 0 && frac == 0.0 {
            return None;
        }
        let live = prompt_box::pinned(m)?;
        let top = m.size().lines.checked_sub(live.len())?;
        Some(Self { live, top, offset })
    }

    /// The rows of the pane that show the scrolled text: down to the rule, or less where the
    /// view itself would show the pinned rows a second time.
    fn text_rows(&self) -> usize {
        self.top.min(self.live.start + self.offset)
    }
}

/// A cell under the pointer.
#[derive(Clone, Copy)]
struct Pointed {
    /// In rows of the view. In the pinned prompt it is the row its live line has there, which
    /// can be below the screen.
    cell: MCell,
    /// In the pinned prompt: how far the view is scrolled.
    pinned: Option<usize>,
    /// Where no text is: above the pinned rule or on an empty row above the prompt area; `cell`
    /// is then the last text row above.
    blank: bool,
    /// On an empty row above Claude's prompt area: the line that area starts on.
    gap: Option<i32>,
    /// The viewport row of the line shown there, which in a folded pane is not `cell.row`.
    line_row: i32,
    /// On a row of a folded pane that is no line: it stands at the end of the line above.
    between: bool,
}

impl Pointed {
    /// The cell as the program knows it: in the pinned prompt, on the live screen.
    fn on_screen(self) -> MCell {
        MCell {
            row: self.cell.row - self.pinned.unwrap_or(0),
            ..self.cell
        }
    }
}

/// Folding in one view: the rows of the last frame, the pane row and column of a press on a
/// part, and what the last click changed. What is open belongs to the terminal.
#[derive(Default)]
pub struct Folding {
    pub rows: Vec<Option<FoldRow>>,
    press: Option<(usize, usize)>,
    last: Option<fold::Toggled>,
}

/// Which row shows which line. `claude`: the pane runs Claude and no line is shown in part.
fn row_map(m: &TermModel, claude: bool) -> RowMap {
    if claude {
        RowMap::claude(m)
    } else {
        RowMap::default()
    }
}

/// The runs of terminal lines that the rows of a folded pane show.
fn shown_runs(rows: &[Option<FoldRow>]) -> Vec<Range<i32>> {
    let mut runs: Vec<Range<i32>> = Vec::new();
    for row in rows.iter().flatten() {
        if let FoldRow::Line(l) = *row {
            match runs.last_mut() {
                Some(run) if run.end == l => run.end = l + 1,
                _ => runs.push(l..l + 1),
            }
        }
    }
    runs
}

/// A link's cells as (over the scrolled text, in the pinned prompt), the latter in pane rows.
fn split_link(
    mut cells: Vec<CharCell>,
    in_prompt: bool,
    pinned: Option<&Pinned>,
) -> (Vec<CharCell>, Vec<CharCell>) {
    let Some(p) = pinned.filter(|_| in_prompt) else {
        return (cells, Vec::new());
    };
    let top = p.top as i32;
    let shift = top - (p.offset + p.live.start) as i32;
    for c in &mut cells {
        c.row += shift;
    }
    cells.retain(|c| c.row >= top);
    (Vec::new(), cells)
}
/// Bundled (see `tokens::fonts`).
pub const FONT_FAMILY: &str = "JetBrains Mono";

#[derive(Clone, Copy, Default)]
struct Metrics {
    origin: Point<Pixels>,
    cell_w: f32,
    cell_h: f32,
    cols: usize,
    rows: usize,
    width: f32,
    height: f32,
}

pub struct TerminalView {
    handle: TerminalHandle,
    /// Where a pasted picture is saved.
    pasted_dir: PathBuf,
    focus: FocusHandle,
    router: WheelRouter,
    pub(crate) find: Option<FindBar>,
    drag: Option<Drag>,
    /// Where the right-click menu is open.
    menu: Option<Point<Pixels>>,
    /// The pointer is over the scrollbar gutter.
    over_bar: bool,
    /// The pointer is on the lower edge of a box.
    over_edge: bool,
    /// Wheel motion over a box that is less than a line.
    box_scroll: f32,
    metrics: Rc<Cell<Metrics>>,
    want_focus: bool,
    pressed: Option<MouseButtonKind>,
    last_cell: Option<MCell>,
    /// Title and exit code last reported through [`TerminalChanged`].
    reported: (Option<String>, Option<u32>),
    /// Where the pointer is, while it is over this terminal. The cell under it is worked out when
    /// asked, as scrolling and output change it.
    pointer: Option<Point<Pixels>>,
    hover: Option<Hover>,
    /// The line and character last looked up, so a still pointer asks the disk once.
    probed: Option<(String, usize)>,
    /// The terminal's `screen_epoch` this view's state belongs to.
    epoch: u64,
    /// The text an IME or dictation is still composing, drawn at the cursor. It is not sent until
    /// it is committed.
    composing: String,
    /// The selection was started in the pinned prompt, which it then does not leave.
    select_pinned: bool,
    /// The selection was started below the empty rows, so that a drag into them ends at the
    /// start of the prompt area, not at the end of the conversation.
    select_below: bool,
    seen_output: Option<u64>,
    #[cfg(test)]
    jump_at: Rc<Cell<Bounds<Pixels>>>,
    /// Which row showed which line in the last frame.
    #[cfg(test)]
    placed: Rc<Cell<RowMap>>,
    /// What is drawn folded, for a Claude that prints in full.
    pub folding: Rc<RefCell<Folding>>,
    /// The arrow keys the last click in Claude's prompt sent.
    #[cfg(test)]
    pub moved: Vec<u8>,
    /// Claude waited on a choice at the last output.
    asked: bool,
    _wake: Task<()>,
}

impl EventEmitter<TerminalChanged> for TerminalView {}
impl EventEmitter<OpenPath> for TerminalView {}
impl EventEmitter<TerminalNotice> for TerminalView {}

/// Something that failed, to tell the user.
pub struct TerminalNotice(pub String);

/// The bytes and extension of a pasted picture's file: its own format, but BMP, which Windows
/// gives for a screenshot and Claude Code does not read, becomes PNG.
fn picture_file(image: Image) -> Result<(Vec<u8>, &'static str), String> {
    let extension = match image.format {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Webp => "webp",
        ImageFormat::Gif => "gif",
        ImageFormat::Svg => "svg",
        ImageFormat::Tiff => "tif",
        ImageFormat::Ico => "ico",
        ImageFormat::Pnm => "pnm",
        ImageFormat::Bmp => {
            let decoded =
                image::load_from_memory_with_format(&image.bytes, image::ImageFormat::Bmp)
                    .map_err(|e| e.to_string())?;
            let mut png = Cursor::new(Vec::new());
            decoded
                .write_to(&mut png, image::ImageFormat::Png)
                .map_err(|e| e.to_string())?;
            return Ok((png.into_inner(), "png"));
        }
    };
    Ok((image.bytes, extension))
}

pub fn rgb_to_hsla(c: Rgb) -> Hsla {
    gpui::rgb((c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32).into()
}

/// The terminal palette: the same dark one in both themes.
pub fn terminal_palette() -> Palette {
    let rgb = |v: u32| {
        let [_, r, g, b] = v.to_be_bytes();
        Rgb { r, g, b }
    };
    Palette {
        fg: rgb(term::FG),
        bg: rgb(term::BG),
        ansi: term::ANSI.map(rgb),
    }
}

impl TerminalView {
    /// The wake-up task is app-level (not tied to a window) so the view can move between windows.
    pub fn new(handle: TerminalHandle, pasted_dir: PathBuf, cx: &mut Context<Self>) -> Self {
        let rx = handle.subscribe();
        let h2 = handle.clone();
        let wake = cx.spawn(async move |this, cx| {
            while rx.recv_async().await.is_ok() {
                h2.ack_wake();
                if this.update(cx, |t, cx| t.refresh(cx)).is_err() {
                    break;
                }
            }
        });
        let handle_epoch = handle.with_model(|m| m.screen_epoch());
        Self {
            handle,
            pasted_dir,
            focus: cx.focus_handle(),
            router: WheelRouter::default(),
            find: None,
            drag: None,
            menu: None,
            over_bar: false,
            over_edge: false,
            box_scroll: 0.0,
            metrics: Rc::new(Cell::new(Metrics::default())),
            want_focus: true,
            pressed: None,
            last_cell: None,
            reported: (None, None),
            pointer: None,
            hover: None,
            probed: None,
            epoch: handle_epoch,
            composing: String::new(),
            select_pinned: false,
            select_below: false,
            seen_output: None,
            #[cfg(test)]
            jump_at: Rc::default(),
            #[cfg(test)]
            placed: Rc::default(),
            folding: Rc::default(),
            #[cfg(test)]
            moved: Vec::new(),
            asked: false,
            _wake: wake,
        }
    }

    /// The terminal swaps screens when a Claude run starts or ends: what belonged to the old
    /// one goes. The core already clears the selection and shows the live screen.
    fn sync_screen(&mut self) {
        let epoch = self.handle.with_model(|m| m.screen_epoch());
        if mem::replace(&mut self.epoch, epoch) == epoch {
            return;
        }
        self.router.pixel.reset();
        self.drag = None;
        self.hover = None;
        self.probed = None;
        self.seen_output = None;
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.sync_screen();
        let state = (self.handle.title(), self.handle.exit_status());
        if state != self.reported || self.handle.has_signals() {
            self.reported = state;
            cx.emit(TerminalChanged);
        }
        self.show_a_new_question();
        self.check_hover();
        self.find_output(cx);
        cx.notify();
    }

    /// A permission prompt or question that appears always brings the bottom into view.
    fn show_a_new_question(&mut self) {
        let asks = self.handle.runs_claude() && self.handle.with_model(|m| prompt_box::asks(m));
        if !mem::replace(&mut self.asked, asks) && asks {
            self.handle.with_model(|t| t.scroll_to_bottom());
            self.router.pixel.reset();
        }
    }

    /// Whether the pane is drawn folded.
    fn folded(&self) -> bool {
        self.handle.runs_claude() && self.handle.with_model(|m| m.folds())
    }

    /// The part of a line the picture is moved by; folded rows move by whole lines.
    fn frac(&self) -> f32 {
        if self.folded() {
            0.0
        } else {
            self.router.pixel.frac
        }
    }

    /// The pinned prompt: a Claude Session, scrolled up, with a box that is found.
    fn pinned(&self) -> Option<Pinned> {
        if !self.handle.runs_claude() {
            return None;
        }
        let frac = self.frac();
        self.handle.with_model(|m| Pinned::in_model(m, frac))
    }

    /// What a wake from the terminal does, for output fed to the model directly.
    #[cfg(test)]
    pub fn output_arrived(&mut self, cx: &mut Context<Self>) {
        self.refresh(cx);
    }

    /// The pane row the pinned prompt starts on and the live rows it shows.
    #[cfg(test)]
    pub fn pinned_at(&self) -> Option<(usize, Range<usize>)> {
        self.pinned().map(|p| (p.top, p.live))
    }

    #[cfg(test)]
    pub fn jump(&self) -> Option<bool> {
        let output = self.handle.with_model(|m| m.output_count());
        self.seen_output.map(|seen| output > seen)
    }

    #[cfg(test)]
    pub fn jump_bounds(&self) -> Bounds<Pixels> {
        self.jump_at.get()
    }

    /// Find moved the view: a part of a line scrolled before no longer applies.
    pub(crate) fn scrolled_by_find(&mut self) {
        self.router.pixel.reset();
    }

    pub fn request_focus(&mut self, cx: &mut Context<Self>) {
        self.want_focus = true;
        cx.notify();
    }

    fn cell_at(&self, pos: Point<Pixels>) -> Pointed {
        let m = self.metrics.get();
        let x = (pos.x - m.origin.x).as_f32().max(0.0);
        let y = (pos.y - m.origin.y).as_f32().max(0.0);
        let mut row = ((y / m.cell_h.max(1.0)) as usize).min(m.rows.saturating_sub(1));
        let mut pinned = None;
        let mut blank = false;
        let mut between = false;
        let mut gap = None;
        let mut line_row = None;
        let prompt = self.pinned();
        if let Some(p) = prompt.as_ref().filter(|p| row >= p.top) {
            row = p.live.start + (row - p.top) + p.offset;
            pinned = Some(p.offset);
        } else {
            if let Some(p) = &prompt {
                blank = row >= p.text_rows();
                row = row.min(p.text_rows().saturating_sub(1));
            }
            if self.folded() {
                let offset = self.handle.with_model(|m| m.display_offset());
                let offset = i32::try_from(offset).unwrap_or(i32::MAX);
                let folding = self.folding.borrow();
                let line = |r: &Option<FoldRow>| match r {
                    Some(FoldRow::Line(l)) => Some(l.saturating_add(offset)),
                    _ => None,
                };
                if let Some(at) = folding.rows.get(row) {
                    line_row = line(at);
                    if line_row.is_none() {
                        blank = true;
                        between = true;
                        line_row = folding.rows[..row].iter().rev().find_map(line);
                        if at.is_none() {
                            gap = folding.rows[row..].iter().find_map(line);
                        }
                    }
                }
            } else if prompt.is_none() {
                let map = self.row_map();
                // A row of the pane, far below `i32::MAX`.
                let line = i32::try_from(row).ok().and_then(|r| map.line(r));
                match line.and_then(|l| usize::try_from(l).ok()) {
                    Some(line) => row = line,
                    None => {
                        gap = map.area_start().and_then(|a| i32::try_from(a).ok());
                        blank = true;
                        row = map.area_start().unwrap_or(0).saturating_sub(1);
                    }
                }
            }
        }
        Pointed {
            cell: MCell {
                col: ((x / m.cell_w.max(1.0)) as usize).min(m.cols.saturating_sub(1)),
                row,
            },
            line_row: line_row.unwrap_or_else(|| i32::try_from(row).unwrap_or(i32::MAX)),
            pinned,
            blank,
            between,
            gap,
        }
    }

    #[cfg(test)]
    /// The pane row that shows the viewport row `row`; `None` when a fold or box hides it.
    fn pane_row(&self, map: RowMap, row: i32) -> Option<i32> {
        if !self.folded() {
            return Some(map.row(row));
        }
        let offset = self.handle.with_model(|m| m.display_offset());
        let line = row - i32::try_from(offset).unwrap_or(0);
        let rows = &self.folding.borrow().rows;
        let at = rows.iter().position(|r| *r == Some(FoldRow::Line(line)))?;
        i32::try_from(at).ok()
    }

    /// The pane row under `pos`, which can be above or below the pane.
    fn pane_row_at(&self, pos: Point<Pixels>) -> i32 {
        let m = self.metrics.get();
        // A display-sized count of rows.
        #[allow(clippy::cast_possible_truncation)]
        let row = ((pos.y - m.origin.y).as_f32() / m.cell_h.max(1.0)).floor() as i32;
        row
    }

    /// The drag a press at `pos` starts, on the lower edge of a box.
    fn edge_under(&self, pos: Point<Pixels>) -> Option<fold_box::EdgeDrag> {
        let (row, _) = self.part_under(pos)?;
        let folding = self.folding.borrow();
        self.handle
            .with_model(|t| fold_box::edge_at(t, &folding.rows, row))
    }

    /// Moves the dragged lower edge to the pointer.
    fn drag_edge(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(Drag::Edge(drag, from)) = self.drag else {
            return;
        };
        let by = self.pane_row_at(pos) - from;
        let mut folding = self.folding.borrow_mut();
        // Once it moved, the release is no click.
        if by != 0 {
            folding.press = None;
        }
        if folding.press.is_none() {
            let rows = self.handle.with_model(|t| {
                fold_box::drag_edge(t, &folding.rows, drag, by);
                fold::layout(t)
            });
            folding.rows = rows;
            cx.notify();
        }
    }

    /// The wheel over a box: true when the box takes it.
    fn box_wheel(&mut self, pos: Point<Pixels>, lines: f32, cx: &mut Context<Self>) -> bool {
        let row = self.part_under(pos).map(|(row, _)| row);
        let mut folding = self.folding.borrow_mut();
        let takes = row.filter(|&row| {
            self.handle
                .with_model(|t| fold_box::can_wheel(t, &folding.rows, row, lines > 0.0))
        });
        let Some(row) = takes else {
            self.box_scroll = 0.0;
            return false;
        };
        self.box_scroll += lines;
        // A wheel step is a few lines.
        #[allow(clippy::cast_possible_truncation)]
        let whole = self.box_scroll.trunc() as i32;
        self.box_scroll = self.box_scroll.fract();
        if whole != 0 {
            let rows = self.handle.with_model(|t| {
                fold_box::wheel(t, &folding.rows, row, whole);
                fold::layout(t)
            });
            folding.rows = rows;
            cx.notify();
        }
        true
    }

    /// The pane rows the hovered link is drawn on.
    #[cfg(test)]
    pub fn link_rows(&self) -> Vec<i32> {
        let Some(h) = &self.hover else {
            return Vec::new();
        };
        let (over, prompt) = split_link(h.cells.clone(), h.pinned, self.pinned().as_ref());
        let map = self.row_map();
        let over = over.iter().filter_map(|c| self.pane_row(map, c.row));
        let mut rows: Vec<i32> = over.chain(prompt.iter().map(|c| c.row)).collect();
        rows.dedup();
        rows
    }

    /// The map of the screen as it is now.
    fn row_map(&self) -> RowMap {
        let claude = self.handle.runs_claude() && self.frac() == 0.0;
        self.handle.with_model(|m| row_map(m, claude))
    }

    /// The pane row and column under `pos`, where a click opens or folds a part.
    fn part_under(&self, pos: Point<Pixels>) -> Option<(usize, usize)> {
        let folding = self.folding.borrow();
        if !self.folded() {
            return None;
        }
        let m = self.metrics.get();
        let cell = |at: Pixels, size: f32| (at.as_f32().max(0.0) / size.max(1.0)) as usize;
        let at = (
            cell(pos.y - m.origin.y, m.cell_h),
            cell(pos.x - m.origin.x, m.cell_w),
        );
        // The pinned prompt is drawn over the rows under it.
        if self.pinned().is_some_and(|p| at.0 >= p.top) {
            return None;
        }
        let row = (*folding.rows.get(at.0)?)?;
        self.handle
            .with_model(|t| fold::part_at(t, row).map(|_| at))
    }

    fn mode(&self) -> TermMode {
        self.handle.with_model(|m| m.mode())
    }

    pub fn handle(&self) -> &TerminalHandle {
        &self.handle
    }

    fn line_at(&self, at: Pointed) -> Option<LineAt> {
        if at.blank {
            return None;
        }
        self.handle
            .with_model(|m| line_at(m, at.line_row, at.cell.col))
    }

    /// Drops the hover when the text under the pointer is no longer the one looked up, else
    /// keeps it on the rows that text is on now.
    fn check_hover(&mut self) {
        if self.hover.is_none() && self.probed.is_none() {
            return;
        }
        let now = self.pointer.and_then(|pos| {
            let at = self.cell_at(pos);
            Some((at.pinned.is_some(), self.line_at(at)?))
        });
        match (now, &self.probed) {
            (Some((pinned, l)), Some((text, _))) if l.text == *text => {
                if let Some(h) = &mut self.hover
                    && let Some(cells) = l.cells.get(h.start..h.end)
                {
                    h.cells = cells.to_vec();
                    h.pinned = pinned;
                }
            }
            _ => {
                self.hover = None;
                self.probed = None;
            }
        }
    }

    fn clear_hover(&mut self, cx: &mut Context<Self>) {
        self.probed = None;
        if self.hover.take().is_some() {
            cx.notify();
        }
    }

    /// Looks for a file path under `cell`, off the UI thread. With `open`, opens what it finds
    /// (a click that came before the hover did), and finding nothing moves Claude's cursor there.
    fn probe(&mut self, at: Pointed, open: bool, cx: &mut Context<Self>) {
        let pinned = at.pinned.is_some();
        // The live cell, taken now: the view can scroll while the disk is asked.
        let to = (open && !at.blank).then(|| {
            let offset = self.handle.with_model(|m| m.display_offset());
            (at.line_row - offset as i32, at.cell.col)
        });
        let Some(line) = self.line_at(at) else {
            self.move_cursor(to, cx);
            return self.clear_hover(cx);
        };
        let key = (line.text.clone(), line.index);
        if !open && self.probed.as_ref() == Some(&key) {
            return;
        }
        let covered = self
            .hover
            .as_ref()
            .is_some_and(|h| h.text == line.text && (h.start..h.end).contains(&line.index));
        if !open && covered {
            self.probed = Some(key);
            return;
        }
        if self.hover.is_some() && !covered {
            self.hover = None;
            cx.notify();
        }
        self.probed = Some(key.clone());
        if pathref::candidates_at(&line.text, line.index).is_empty() {
            return self.move_cursor(to, cx);
        }
        let handle = self.handle.clone();
        cx.spawn(async move |this, cx| {
            let (text, index) = key.clone();
            let found = cx
                .background_executor()
                .spawn(async move {
                    let bases: Vec<PathBuf> = handle
                        .current_folder()
                        .into_iter()
                        .chain(handle.spec().cwd.clone())
                        .collect();
                    pathref::find(&text, index, &bases)
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                let Some((r, path)) = found else {
                    return v.move_cursor(to, cx);
                };
                let target = OpenPath {
                    path,
                    line: r.line,
                    column: r.column,
                };
                if open {
                    cx.emit(target);
                } else if v.probed.as_ref() == Some(&key) {
                    v.hover = Some(Hover {
                        cells: line.cells[r.start..r.end].to_vec(),
                        text: line.text,
                        start: r.start,
                        end: r.end,
                        open: target,
                        pinned,
                    });
                    // The view may have scrolled while the disk was asked.
                    v.check_hover();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Moves the text cursor of a Claude Session to the live cell `to`, when that is a
    /// character of its prompt. The view does not leave what is being read.
    fn move_cursor(&mut self, to: Option<(i32, usize)>, cx: &mut Context<Self>) {
        let Some((line, col)) = to.filter(|_| self.handle.runs_claude()) else {
            return;
        };
        let keys = self
            .handle
            .with_model(|m| prompt_box::cursor_keys(m, line, col));
        if let Some(keys) = keys.filter(|k| !k.is_empty()) {
            self.send(&keys, cx);
            #[cfg(test)]
            {
                self.moved = keys;
            }
        }
    }

    /// Ctrl+click (Cmd+click on macOS) on a path, or in Claude's prompt text. True when the
    /// click was taken: a program reading the mouse still gets it anywhere that is not an
    /// existing file.
    fn open_at(&mut self, pos: Point<Pixels>, mouse_mode: bool, cx: &mut Context<Self>) -> bool {
        self.pointer = Some(pos);
        self.check_hover();
        let at = self.cell_at(pos);
        let under = self.line_at(at);
        let hit = self.hover.as_ref().zip(under).and_then(|(h, l)| {
            (h.text == l.text && (h.start..h.end).contains(&l.index)).then(|| h.open.clone())
        });
        match hit {
            Some(target) => cx.emit(target),
            None if mouse_mode => return false,
            None => self.probe(at, true, cx),
        }
        true
    }

    fn on_modifiers(
        &mut self,
        ev: &ModifiersChangedEvent,
        _w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.pointer {
            Some(pos) if ev.modifiers.secondary(cx) => self.probe(self.cell_at(pos), false, cx),
            _ => self.clear_hover(cx),
        }
    }

    fn send_mouse(
        &self,
        button: MouseButtonKind,
        action: MouseAction,
        mods: MouseMods,
        cell: MCell,
    ) {
        let sgr = self.mode().contains(TermMode::SGR_MOUSE);
        if let Some(bytes) = mouse::encode(sgr, button, action, mods, cell) {
            self.handle.write(&bytes);
        }
    }

    /// At `let bytes = if m.control && m.alt && …`: AltGr on Windows reports ctrl+alt with the
    /// composed character.
    fn on_key(&mut self, ev: &KeyDownEvent, _w: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let m = ks.modifiers;
        self.menu = None;
        let mods = KeyMods {
            ctrl: m.control,
            alt: m.alt,
            shift: m.shift,
        };
        let selected = self.selection_text().is_some();
        let mac = cfg!(target_os = "macos");
        match clipboard_key(&ks.key, mods, m.platform, mac, selected) {
            Some(ClipKey::Copy) => return self.copy(cx),
            Some(ClipKey::Paste) => return self.paste(cx),
            None => {}
        }
        if m.function {
            return;
        }
        if let Some(bytes) = self.line_bytes(&ks.key, mods, m.platform) {
            self.send_key(&ks.key, mods, &bytes, cx);
            cx.stop_propagation();
            return;
        }
        if m.platform {
            return;
        }
        if self.ends_reading(&ks.key, mods) {
            self.go_live();
        }
        let key_char = ks.key_char.as_deref();
        // macOS holds a repeated key back for its accent panel: a terminal repeats it.
        let repeat = mac && ev.is_held && key_char.is_some();
        if !repeat && types_text(&ks.key, key_char, mods, ev.prefer_character_input) {
            return;
        }
        let bytes = if m.control && m.alt && key_char.is_some_and(|s| !s.is_empty()) {
            key_char.map(|s| s.as_bytes().to_vec())
        } else {
            self.encode(&ks.key, key_char, mods)
        };
        if let Some(bytes) = bytes {
            self.send_key(&ks.key, mods, &bytes, cx);
            // Or the platform delivers the same key again as text, through the input handler.
            cx.stop_propagation();
        }
    }

    fn key_context(&self) -> KeyContext {
        let mode = self.mode();
        KeyContext {
            app_cursor: mode.contains(TermMode::APP_CURSOR),
            alt_screen: mode.contains(TermMode::ALT_SCREEN),
            claude: self.handle.runs_claude(),
            windows: cfg!(windows),
            mac: cfg!(target_os = "macos"),
            zsh: false,
        }
    }

    fn encode(&self, key: &str, key_char: Option<&str>, mods: KeyMods) -> Option<Vec<u8>> {
        encode_terminal_key(key, key_char, mods, self.key_context())
    }

    fn line_bytes(&self, key: &str, mods: KeyMods, cmd: bool) -> Option<Vec<u8>> {
        if key == "backspace" {
            return delete_line_key(key, mods, cmd, self.key_context());
        }
        if !matches!(key, "left" | "right") {
            return None;
        }
        let spec = &self.handle.spec().program;
        let zsh = !cfg!(windows)
            && match spec {
                Some(program) => is_zsh(program),
                None => is_zsh(&default_shell().program),
            };
        let ctx = KeyContext {
            zsh,
            ..self.key_context()
        };
        line_key(key, mods, cmd, ctx)
    }

    /// Enter that submits the prompt, or Esc on an empty one: what follows is at the bottom.
    fn ends_reading(&self, key: &str, mods: KeyMods) -> bool {
        if mods.ctrl || mods.alt || mods.shift {
            return false;
        }
        self.handle.with_model(|m| match key {
            "enter" => !prompt_box::enter_adds_a_line(m),
            "escape" => prompt_box::prompt_is_empty(m),
            _ => false,
        })
    }

    /// [`Self::send`] for a pressed key. In Claude Code a Ctrl key decides by itself where the
    /// view goes: see [`ctrl_key_shows_bottom`].
    fn send_key(&mut self, key: &str, mods: KeyMods, bytes: &[u8], cx: &mut Context<Self>) {
        let bottom = ctrl_key_shows_bottom(key, mods).filter(|_| self.handle.runs_claude());
        let Some(bottom) = bottom else {
            return self.send(bytes, cx);
        };
        self.composing.clear();
        if bottom {
            self.go_live();
        } else {
            self.handle.with_model(|t| t.clear_selection());
        }
        self.handle.write_user(bytes);
        cx.notify();
    }

    /// What the user typed: see [`Self::before_input`].
    fn send(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        // A key that was sent ends any composition: its underlined text must not stay.
        self.composing.clear();
        self.before_input();
        self.handle.write_user(bytes);
        cx.notify();
    }

    fn send_tab(&mut self, shift: bool, cx: &mut Context<Self>) {
        let mods = KeyMods {
            shift,
            ..KeyMods::default()
        };
        if let Some(bytes) = self.encode("tab", None, mods) {
            self.send(&bytes, cx);
        }
    }

    /// UTF-16 length of the unfinished text, which is how the platform counts it.
    fn composed(&self) -> usize {
        self.composing.encode_utf16().count()
    }

    #[cfg(test)]
    pub fn composing(&self) -> &str {
        &self.composing
    }

    /// Left edge of the grid in window coordinates, as of the last frame.
    #[cfg(test)]
    pub fn origin_x(&self) -> Pixels {
        self.metrics.get().origin.x
    }

    /// The cell, as (column, row), of the last press or drag the program was told of.
    #[cfg(test)]
    pub fn reported_cell(&self) -> Option<(usize, usize)> {
        self.last_cell.map(|c| (c.col, c.row))
    }

    #[cfg(test)]
    pub fn placed(&self) -> RowMap {
        self.placed.get()
    }

    /// The top of the grid and the height of a row, as of the last frame.
    #[cfg(test)]
    pub fn rows_at(&self) -> (Pixels, f32) {
        let m = self.metrics.get();
        (m.origin.y, m.cell_h)
    }

    pub fn selection_text(&self) -> Option<String> {
        self.handle.with_model(|t| t.selection_text())
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.selection_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.handle.with_model(|t| t.clear_selection());
            cx.notify();
        }
    }

    /// Pastes the clipboard's text. A picture without text is saved, and its path is pasted.
    /// Copied files are pasted as their paths.
    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let text = item.text().filter(|t| !t.is_empty());
        let mut files = Vec::new();
        let mut image = None;
        for entry in item.into_entries() {
            match entry {
                ClipboardEntry::ExternalPaths(paths) => files.extend(paths.paths().to_vec()),
                ClipboardEntry::Image(picture) if image.is_none() => image = Some(picture),
                _ => {}
            }
        }
        if text.is_none() && image.is_none() && files.is_empty() {
            return;
        }
        self.before_input();
        match (text, image) {
            _ if !files.is_empty() => self.type_files(&files, cx),
            (Some(text), _) => self.handle.paste(&text),
            (None, Some(image)) => self.paste_image(image, cx),
            (None, None) => {}
        }
        cx.notify();
    }

    /// Before input goes in: the selection goes, and the view goes to the live screen unless the
    /// pinned prompt shows where the input lands.
    fn before_input(&mut self) {
        if self.pinned().is_some() {
            self.handle.with_model(|t| t.clear_selection());
        } else {
            self.go_live();
        }
    }

    /// The live screen, without a selection.
    fn go_live(&mut self) {
        self.handle.with_model(|t| {
            t.clear_selection();
            t.scroll_to_bottom();
        });
        self.router.pixel.reset();
    }

    fn render_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (offset, output, held) = self
            .handle
            .with_model(|m| (m.display_offset(), m.output_count(), m.held()));
        let shown = offset > 0;
        self.seen_output = shown.then(|| self.seen_output.unwrap_or(output));
        let marked = self.seen_output.is_some_and(|seen| output > seen);
        let m = self.metrics.get();
        if shown && m.height <= 0.0 {
            if m.cell_h <= 0.0 {
                window.request_animation_frame();
            }
            return None;
        }
        let id = self.handle.id().0;
        let fade = transition(
            ElementId::from(SharedString::from(format!("jump-fade-{id}"))),
            if shown { 1.0_f32 } else { 0.0 },
            Transition::new(NORMAL).ease(motion::ease_out),
            window,
            cx,
        );
        if !shown && fade <= 0.0 {
            return None;
        }
        let prompt = self
            .pinned()
            .map_or(0.0, |p| m.height - p.top as f32 * m.cell_h);
        let chip = if held { HIT_TARGET } else { px(0.0) };
        let theme = cx.theme();
        let (popover, border, primary, color) = (
            theme.popover,
            theme.border,
            theme.primary,
            theme.popover_foreground,
        );
        let label = if marked {
            "Jump to bottom, new output"
        } else {
            "Jump to bottom"
        };
        let button = div()
            .id(SharedString::from(format!("jump-{id}")))
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border_1()
            .border_color(border)
            .bg(popover)
            .child(Icon::new(IconName::ArrowDown).text_color(color))
            .when(shown, |d| {
                d.role(Role::Button)
                    .aria_label(label)
                    .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                    .block_mouse_except_scroll()
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(cx.listener(|v, _, window, cx| {
                        v.handle.with_model(|t| t.scroll_to_bottom());
                        v.router.pixel.reset();
                        window.focus(&v.focus, cx);
                        cx.notify();
                    }))
            });
        let wrap = div()
            .absolute()
            .right(px(GUTTER) + space::SM)
            .bottom(px(prompt) + space::SM + chip)
            .size(HIT_TARGET)
            .opacity(fade)
            .child(button)
            .children(marked.then(|| {
                div()
                    .absolute()
                    .top_0()
                    .right_0()
                    .size(space::SM)
                    .rounded_full()
                    .bg(primary)
            }));
        #[cfg(test)]
        let wrap = {
            let at = self.jump_at.clone();
            wrap.child(
                canvas(move |bounds, _, _| at.set(bounds), |_, _, _, _| {})
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            )
        };
        Some(wrap.into_any_element())
    }

    /// Types the paths of files dropped on this terminal, or pasted as files: quoted for what
    /// runs here, a space between and after, no Enter. A path that cannot be typed is left out,
    /// with a notice.
    fn type_files(&mut self, files: &[PathBuf], cx: &mut Context<Self>) {
        let reader = self.handle.path_reader();
        let paths: Vec<&str> = files.iter().filter_map(|p| p.to_str()).collect();
        let unnamed = files.len() - paths.len();
        match type_paths(paths.iter().copied(), reader) {
            Some((text, refused)) => {
                self.handle.paste(&text);
                let refused = refused + unnamed;
                if refused > 0 {
                    let notice =
                        TerminalNotice(format!("{refused} dropped file(s) could not be typed"));
                    cx.emit(notice);
                }
            }
            None => {
                let notice = TerminalNotice("Dropped files could not be typed".to_owned());
                cx.emit(notice);
            }
        }
        cx.notify();
    }

    /// Saves `image` off the UI thread. What is typed meanwhile goes in after its path.
    fn paste_image(&mut self, image: Image, cx: &mut Context<Self>) {
        let held = self.handle.hold_paste();
        let dir = self.pasted_dir.clone();
        let save = cx.background_executor().spawn(async move {
            let (bytes, extension) = picture_file(image)?;
            let path = pasted::save(
                &dir,
                &bytes,
                extension,
                kiln_core::time::OffsetDateTime::now_utc(),
            )
            .map_err(|e| e.to_string())?;
            if held.paste_path(&path) {
                Ok(())
            } else {
                Err("its path cannot be typed".to_owned())
            }
        });
        cx.spawn(async move |this, cx| {
            if let Err(e) = save.await {
                let notice = TerminalNotice(format!("Could not paste the picture: {e}"));
                let _ = this.update(cx, |_, cx| cx.emit(notice));
            }
        })
        .detach();
    }

    /// Files dropped from the system on this terminal: it takes the focus, then types them.
    pub(crate) fn drop_files(
        &mut self,
        files: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        self.before_input();
        self.type_files(files, cx);
    }

    fn on_paste(&mut self, _: &Paste, _w: &mut Window, cx: &mut Context<Self>) {
        self.paste(cx);
    }

    /// The cell and half under `pos`, clamped to the screen, and whether it is in the pinned
    /// prompt.
    fn select_at(&self, pos: Point<Pixels>) -> (SelectAt, bool) {
        let m = self.metrics.get();
        let x = (pos.x - m.origin.x).as_f32().max(0.0) / m.cell_w.max(1.0);
        let at = self.cell_at(pos);
        let last = m.cols.saturating_sub(1);
        let (row, col, right_half) = match at.gap {
            Some(area) if self.select_below => (area, 0, false),
            Some(_) => (at.line_row, last, true),
            None if at.between => (at.line_row, last, true),
            None => {
                let right_half = x.fract() >= 0.5 || x >= m.cols as f32;
                (at.line_row, at.cell.col, right_half)
            }
        };
        let select = SelectAt {
            row,
            col,
            right_half,
        };
        (select, at.pinned.is_some())
    }

    /// A press that selects: Shift extends what is there, else a new selection starts.
    fn press_selection(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        let by = SelectBy::clicks(ev.click_count);
        // There is no word or line on the blank rows.
        if !matches!(by, SelectBy::Character) && self.cell_at(ev.position).blank {
            self.handle.with_model(|t| t.clear_selection());
            return cx.notify();
        }
        let (at, pinned) = self.select_at(ev.position);
        let same_side = mem::replace(&mut self.select_pinned, pinned) == pinned;
        let extend = same_side && ev.modifiers.shift && ev.click_count < 2;
        let area = self.row_map().area_start();
        let area = area.and_then(|a| i32::try_from(a).ok());
        let extended = self.handle.with_model(|t| {
            let extended = extend && t.extend_selection(at);
            if !extended {
                t.start_selection(at, by);
            }
            extended
        });
        if !extended {
            self.select_below = area.is_some_and(|a| at.row >= a);
        }
        self.drag = Some(Drag::Select);
        cx.notify();
    }

    /// Extends the selection to `pos`, scrolling when it is above or below the terminal.
    fn drag_selection(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let under = self.part_under(pos);
        self.folding
            .borrow_mut()
            .press
            .take_if(|at| under != Some(*at));
        let m = self.metrics.get();
        let lh = m.cell_h.max(1.0);
        let y = (pos.y - m.origin.y).as_f32();
        let rule = self.pinned().map(|p| p.top as f32 * lh);
        let pinned = rule.filter(|_| self.select_pinned);
        let end = rule.filter(|_| !self.select_pinned).unwrap_or(m.height);
        // A display-sized count of lines.
        #[allow(clippy::cast_possible_truncation)]
        let lines = if pinned.is_some() {
            0
        } else if y < 0.0 {
            (-y / lh).ceil() as i32
        } else if y > end {
            -(((y - end) / lh).ceil() as i32)
        } else {
            0
        };
        if lines != 0 {
            self.router.pixel.reset();
            self.handle.with_model(|t| t.scroll_rows(lines));
            if self.folded() {
                self.folding.borrow_mut().rows = self.handle.with_model(|t| fold::layout(t));
            }
        }
        let mut to = pos;
        match self.pinned() {
            Some(p) if self.select_pinned => {
                to.y = to.y.max(m.origin.y + px(p.top as f32 * lh));
            }
            Some(p) => to.y = to.y.min(m.origin.y + px(p.top as f32 * lh - 1.0)),
            None => {}
        }
        let (at, _) = self.select_at(to);
        self.handle.with_model(|t| t.extend_selection(at));
        cx.notify();
    }

    fn render_menu(&self, pos: Point<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let selected = self.selection_text().is_some();
        let row = |name: &'static str, on: bool, action: ClipKey, cx: &mut Context<Self>| {
            div()
                .id(name)
                .flex()
                .items_center()
                .min_h(HIT_TARGET)
                .px(space::MD)
                .rounded(radius::MD)
                .text_size(text::SMALL)
                .text_color(if on {
                    theme.popover_foreground
                } else {
                    theme.muted_foreground
                })
                .when(on, |d| d.cursor_pointer().hover(|d| d.bg(theme.border)))
                .child(name)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |v, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        v.menu = None;
                        match action {
                            ClipKey::Copy => v.copy(cx),
                            ClipKey::Paste => v.paste(cx),
                        }
                        cx.notify();
                    }),
                )
        };
        let menu = div()
            .occlude()
            .flex()
            .flex_col()
            .min_w(px(120.0))
            .p(space::XS)
            .rounded(radius::MD)
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .on_mouse_down_out(cx.listener(|v, _: &MouseDownEvent, _, cx| {
                v.menu = None;
                cx.notify();
            }))
            .child(row("Copy", selected, ClipKey::Copy, cx))
            .child(row("Paste", true, ClipKey::Paste, cx));
        deferred(anchored().position(pos).snap_to_window().child(menu)).into_any_element()
    }

    /// The scrollbar thumb, when there is scrollback to move through.
    pub fn thumb(&self) -> Option<Thumb> {
        let m = self.metrics.get();
        let (history, offset) = self
            .handle
            .with_model(|t| (t.history_size(), t.display_offset()));
        Thumb::new(history, m.rows, offset, m.height, MIN_THUMB)
    }

    /// The thumb of a full-screen program that reads the mouse, which has no scrollback here:
    /// dragging it turns the wheel.
    pub fn relative_thumb(&self) -> Option<RelativeThumb> {
        let offset = match self.drag {
            Some(Drag::Relative(d)) => d.offset,
            _ => 0.0,
        };
        relative_thumb(self.mode(), self.metrics.get().height, offset)
    }

    /// Sends `steps` wheel notches (positive = up) at the middle of the screen.
    fn turn_wheel(&mut self, steps: i32) {
        if steps == 0 {
            return;
        }
        let m = self.metrics.get();
        let cell = MCell {
            col: m.cols / 2,
            row: m.rows / 2,
        };
        let sgr = self.mode().contains(TermMode::SGR_MOUSE);
        self.handle
            .write(&wheel_reports(sgr, steps, MouseMods::default(), cell));
    }

    /// The scrollbar gutter in window coordinates, as of the last frame.
    pub fn gutter(&self) -> Bounds<Pixels> {
        let m = self.metrics.get();
        Bounds::new(
            point(m.origin.x + px(m.width - GUTTER), m.origin.y),
            size(px(GUTTER), px(m.height)),
        )
    }

    fn scroll_to_offset(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.router.pixel.reset();
        self.handle.with_model(|t| {
            let delta = offset as i64 - t.display_offset() as i64;
            t.scroll_lines(i32::try_from(delta).unwrap_or(0));
        });
        self.check_hover();
        cx.notify();
    }

    /// A press in the gutter: take hold of the thumb, or page towards the press on the track.
    ///
    /// At `let notches = i32::try_from(m.rows / …`: A press on the track turns a few notches that
    /// way.
    fn press_scrollbar(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let m = self.metrics.get();
        let y = (pos.y - m.origin.y).as_f32();
        let Some(thumb) = self.thumb() else {
            let Some(thumb) = self.relative_thumb() else {
                return;
            };
            if (thumb.top..thumb.top + thumb.height).contains(&y) {
                self.drag = Some(Drag::Relative(RelativeDrag::new(y)));
                cx.notify();
            } else {
                let notches = i32::try_from(m.rows / 4).unwrap_or(0).max(3);
                self.turn_wheel(if y < thumb.top { notches } else { -notches });
            }
            return;
        };
        if (thumb.top..thumb.top + thumb.height).contains(&y) {
            self.drag = Some(Drag::History(y - thumb.top));
            cx.notify();
        } else {
            let offset = self.handle.with_model(|t| t.display_offset());
            let target = if y < thumb.top {
                offset + m.rows
            } else {
                offset.saturating_sub(m.rows)
            };
            self.scroll_to_offset(target, cx);
        }
    }

    /// At `self.sync_screen();`: A move can arrive before the wake that reports a screen swap.
    ///
    /// At `if self.relative_thumb().is_none()`: The program may have left the full screen while the
    /// thumb was held.
    fn drag_scrollbar(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        self.sync_screen();
        let Some(drag) = self.drag else { return };
        if ev.pressed_button != Some(MouseButton::Left) {
            return self.release_scrollbar(cx);
        }
        match drag {
            Drag::Select => return self.drag_selection(ev.position, cx),
            Drag::Edge(..) => return self.drag_edge(ev.position, cx),
            _ => {}
        }
        let y = (ev.position.y - self.metrics.get().origin.y).as_f32();
        match drag {
            Drag::History(grab) => {
                let Some(thumb) = self.thumb() else { return };
                self.scroll_to_offset(thumb.offset_at(y - grab), cx);
            }
            Drag::Relative(mut d) => {
                if self.relative_thumb().is_none() {
                    return self.release_scrollbar(cx);
                }
                let steps = d.drag_to(y);
                self.drag = Some(Drag::Relative(d));
                self.turn_wheel(steps);
                cx.notify();
            }
            Drag::Select | Drag::Edge(..) => {}
        }
    }

    fn release_scrollbar(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            cx.notify();
        }
    }

    /// At `let dy = if ev.modifiers.shift && delta.y == …`: Windows reports Shift+wheel on the
    /// horizontal axis; here Shift means "Kiln's scrollback".
    ///
    /// At `if let Some(Drag::Select) = self.drag`: The wheel during a drag selects on into the
    /// scrollback.
    ///
    /// At `WheelOutcome::None if self.router.pixel.frac != …`: Motion below one line moves the
    /// picture too.
    fn on_scroll(&mut self, ev: &ScrollEvent, _w: &mut Window, cx: &mut Context<Self>) {
        let m = self.metrics.get();
        let lh = m.cell_h.max(1.0);
        let delta = ev.delta.pixel_delta(px(lh));
        let dy = if ev.modifiers.shift && delta.y == px(0.0) {
            delta.x.as_f32()
        } else {
            delta.y.as_f32()
        };
        let mods = MouseMods {
            shift: ev.modifiers.shift,
            alt: ev.modifiers.alt,
            ctrl: ev.modifiers.control,
        };
        self.menu = None;
        let mouse_mode = self.mode().intersects(TermMode::MOUSE_MODE) && !mods.shift;
        if !mouse_mode && !mods.ctrl && self.box_wheel(ev.position, dy / lh, cx) {
            if let Some(Drag::Select) = self.drag {
                self.drag_selection(ev.position, cx);
            }
            return;
        }
        let cell = self.cell_at(ev.position).on_screen();
        let router = &mut self.router;
        let frac = router.pixel.frac;
        let outcome = self
            .handle
            .with_model(|t| router.route(t, dy, lh, mods, cell));
        match outcome {
            WheelOutcome::Report(bytes) | WheelOutcome::Keys(bytes) => self.handle.write(&bytes),
            WheelOutcome::Scrolled(_) => {
                if let Some(Drag::Select) = self.drag {
                    self.drag_selection(ev.position, cx);
                }
                self.check_hover();
                cx.notify();
            }
            WheelOutcome::None if self.router.pixel.frac != frac => cx.notify(),
            WheelOutcome::None => {}
        }
    }

    fn button_kind(b: MouseButton) -> Option<MouseButtonKind> {
        match b {
            MouseButton::Left => Some(MouseButtonKind::Left),
            MouseButton::Middle => Some(MouseButtonKind::Middle),
            MouseButton::Right => Some(MouseButtonKind::Right),
            _ => None,
        }
    }

    fn mods_of(m: gpui::Modifiers) -> MouseMods {
        MouseMods {
            shift: m.shift,
            alt: m.alt,
            ctrl: m.control,
        }
    }

    /// At `self.handle.with_model(|t| t.clear_selection());`: The program has the mouse now; Kiln's
    /// selection would only be stale.
    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let Some(button) = Self::button_kind(ev.button) else {
            return;
        };
        if ev.position.x >= self.gutter().origin.x
            && (self.thumb().is_some() || self.relative_thumb().is_some())
        {
            if button == MouseButtonKind::Left {
                self.press_scrollbar(ev.position, cx);
            }
            return;
        }
        let mouse_mode = self.mode().intersects(TermMode::MOUSE_MODE) && !ev.modifiers.shift;
        if button == MouseButtonKind::Left {
            let plain = !mouse_mode && !ev.modifiers.secondary(cx) && !ev.modifiers.shift;
            let press = (plain && ev.click_count == 1)
                .then(|| self.part_under(ev.position))
                .flatten();
            let mut folding = self.folding.borrow_mut();
            folding.press = press;
            let last = folding.last.take();
            if let Some(toggled) = last.filter(|_| ev.click_count == 2) {
                self.handle.with_model(|t| fold::undo(t, toggled));
                cx.notify();
            }
            drop(folding);
            // A press on a box's lower edge drags it; released in place, it is a click.
            if press.is_some()
                && let Some(drag) = self.edge_under(ev.position)
            {
                self.drag = Some(Drag::Edge(drag, self.pane_row_at(ev.position)));
                self.handle.with_model(|t| t.clear_selection());
                return cx.notify();
            }
        }
        // The empty rows ignore clicks. The right-click menu is the pane's, not a cell's.
        if self.cell_at(ev.position).gap.is_some()
            && (mouse_mode || button != MouseButtonKind::Right)
        {
            return;
        }
        if button == MouseButtonKind::Left
            && ev.modifiers.secondary(cx)
            && self.open_at(ev.position, mouse_mode, cx)
        {
            return;
        }
        match button {
            MouseButtonKind::Left if !mouse_mode => return self.press_selection(ev, cx),
            MouseButtonKind::Right if !mouse_mode => {
                self.menu = Some(ev.position);
                return cx.notify();
            }
            _ => {}
        }
        if mouse_mode {
            self.handle.with_model(|t| t.clear_selection());
            cx.notify();
            let cell = self.cell_at(ev.position).on_screen();
            self.pressed = Some(button);
            self.last_cell = Some(cell);
            self.send_mouse(
                button,
                MouseAction::Press,
                Self::mods_of(ev.modifiers),
                cell,
            );
        }
    }

    fn on_mouse_up(&mut self, ev: &MouseUpEvent, _w: &mut Window, cx: &mut Context<Self>) {
        let Some(button) = Self::button_kind(ev.button) else {
            return;
        };
        let under = self.part_under(ev.position);
        if button == MouseButtonKind::Left {
            let mut folding = self.folding.borrow_mut();
            if let Some((row, _)) = folding.press.take().filter(|&at| under == Some(at)) {
                folding.last = self
                    .handle
                    .with_model(|t| fold::toggle(t, &folding.rows, row));
                cx.notify();
            }
        }
        if self.pressed.take() == Some(button) {
            let cell = self.cell_at(ev.position).on_screen();
            self.send_mouse(
                button,
                MouseAction::Release,
                Self::mods_of(ev.modifiers),
                cell,
            );
        }
    }

    /// At `if self.drag.is_some()`: The drag itself is followed window-wide (see `render`).
    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, _w: &mut Window, cx: &mut Context<Self>) {
        let over_bar = ev.position.x >= self.gutter().origin.x;
        if self.over_bar != over_bar {
            self.over_bar = over_bar;
            cx.notify();
        }
        if self.drag.is_some() {
            return;
        }
        let over_edge = self.edge_under(ev.position).is_some();
        if self.over_edge != over_edge {
            self.over_edge = over_edge;
            cx.notify();
        }
        let at = self.cell_at(ev.position);
        self.pointer = Some(ev.position);
        if ev.modifiers.secondary(cx) && self.pressed.is_none() {
            self.probe(at, false, cx);
        } else {
            self.clear_hover(cx);
        }
        let mode = self.mode();
        let Some(button) = self.pressed else { return };
        if !mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) {
            return;
        }
        let cell = at.on_screen();
        if self.last_cell != Some(cell) {
            self.last_cell = Some(cell);
            self.send_mouse(button, MouseAction::Drag, Self::mods_of(ev.modifiers), cell);
        }
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

struct Prepared {
    snap: Snapshot,
    /// Where the last frame drew the screen's rows.
    map: RowMap,
    /// The rows of a folded pane and how far it is scrolled.
    folded: Option<(Vec<Option<FoldRow>>, i32)>,
    cell_w: f32,
    cell_h: f32,
    fg: Rgb,
    bg: Rgb,
    /// Top and height of the scrollbar thumb.
    thumb: Option<(f32, f32)>,
    /// What Find tints.
    marks: Vec<Mark>,
    /// The pinned prompt, its rows and what Find tints in them.
    pinned: Option<(Pinned, Snapshot, Vec<Mark>)>,
}

impl Render for TerminalView {
    /// At `div()`: The bar lies beside the terminal, not in it: its keys must not reach the
    /// program.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.want_focus {
            self.want_focus = false;
            window.focus(&self.focus, cx);
        }
        let focused = self.focus.is_focused(window);
        let pal = terminal_palette();
        let handle = self.handle.clone();
        let metrics = self.metrics.clone();
        let frac = self.frac();
        let link: Vec<CharCell> = self
            .hover
            .as_ref()
            .map(|h| h.cells.clone())
            .unwrap_or_default();
        let link_pinned = self.hover.as_ref().is_some_and(|h| h.pinned);
        let dragging = self.drag.is_some();
        let relative_drag = match self.drag {
            Some(Drag::Relative(d)) => d.offset,
            _ => 0.0,
        };
        let alpha = match (dragging, self.over_bar) {
            (true, _) => 0.65,
            (false, true) => 0.5,
            (false, false) => 0.28,
        };
        let view = cx.entity().downgrade();
        let input = cx.entity();
        let focus = self.focus.clone();
        let composing = SharedString::from(self.composing.clone());
        let find_bar = self.render_find(window, cx);
        let find = self.find.as_ref().map(|f| (f.needle.clone(), f.mark));
        let jump = self.render_jump(window, cx);
        #[cfg(test)]
        let placed = self.placed.clone();
        let folding = self.folding.clone();

        let terminal = div()
            .id(SharedString::from(format!(
                "terminal-{}",
                self.handle.id().0
            )))
            .size_full()
            .bg(rgb_to_hsla(pal.bg))
            .track_focus(&self.focus)
            .key_context("Terminal")
            .on_action(cx.listener(Self::on_paste))
            .on_action(cx.listener(|v, _: &SendTab, _, cx| v.send_tab(false, cx)))
            .on_action(cx.listener(|v, _: &SendBackTab, _, cx| v.send_tab(true, cx)))
            .on_key_down(cx.listener(Self::on_key))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_modifiers_changed(cx.listener(Self::on_modifiers))
            .on_hover(cx.listener(|v, over: &bool, _, cx| {
                if !*over {
                    v.over_bar = false;
                    v.pointer = None;
                    v.clear_hover(cx);
                    cx.notify();
                }
            }))
            .when(self.hover.is_some(), |d| d.cursor_pointer())
            .when(
                self.over_edge || matches!(self.drag, Some(Drag::Edge(..))),
                |d| d.cursor(CursorStyle::ResizeRow),
            )
            .child(
                canvas(
                    move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
                        let fnt = font(SharedString::from(FONT_FAMILY));
                        let size = font_size(cx);
                        let fsize = px(size);
                        let ts = window.text_system();
                        let id = ts.resolve_font(&fnt);
                        let cell_w = ts
                            .advance(id, fsize, 'm')
                            .map(|s| s.width.as_f32())
                            .unwrap_or(size * 0.6)
                            .max(1.0);
                        let cell_h =
                            ((ts.ascent(id, fsize) + ts.descent(id, fsize).abs()).as_f32() * 1.1)
                                .ceil()
                                .max(size);
                        let grid = grid_size(
                            bounds.size.width.as_f32(),
                            bounds.size.height.as_f32(),
                            cell_w,
                            cell_h,
                        );
                        let GridSize { cols, lines: rows } = grid;
                        handle.resize(grid);
                        let pinned = handle
                            .runs_claude()
                            .then(|| {
                                handle.with_model(|m| {
                                    Pinned::in_model(m, frac).map(|p| {
                                        let rows = snapshot_live(m, p.live.clone(), &pal);
                                        let marks = find.as_ref().map_or_else(
                                            Vec::new,
                                            |(needle, mark)| {
                                                let mut needle = needle.borrow_mut();
                                                needle.live(m, p.live.clone(), *mark)
                                            },
                                        );
                                        (p, rows, marks)
                                    })
                                })
                            })
                            .flatten();
                        metrics.set(Metrics {
                            origin: bounds.origin,
                            cell_w,
                            cell_h,
                            cols,
                            rows,
                            width: bounds.size.width.as_f32(),
                            height: bounds.size.height.as_f32(),
                        });
                        let claude = handle.runs_claude() && frac == 0.0;
                        let (snap, marks, map) = handle.with_model(|m| {
                            let mut snap = snapshot(m, frac > 0.0, &pal);
                            let mut marks =
                                find.as_ref().map_or_else(Vec::new, |(needle, mark)| {
                                    needle.borrow_mut().visible(m, *mark)
                                });
                            let mut map = row_map(m, claude);
                            if claude && m.folds() {
                                // The fold keeps the prompt area on the bottom edge itself.
                                let mut folding = folding.borrow_mut();
                                folding.rows = fold::layout(m);
                                // A folded pane shows other lines than the viewport.
                                marks = find.as_ref().map_or_else(Vec::new, |(needle, mark)| {
                                    let mut needle = needle.borrow_mut();
                                    shown_runs(&folding.rows)
                                        .into_iter()
                                        .flat_map(|run| needle.lines(m, run, *mark))
                                        .collect()
                                });
                                snap = fold::snapshot(m, &folding.rows, &mut marks, &pal);
                                map = RowMap::default();
                            } else {
                                folding.borrow_mut().rows.clear();
                                map.place(&mut snap, &mut marks);
                            }
                            #[cfg(test)]
                            placed.set(map);
                            (snap, marks, map)
                        });
                        let height = bounds.size.height.as_f32();
                        let thumb = handle.with_model(|t| {
                            Thumb::new(
                                t.history_size(),
                                rows,
                                t.display_offset(),
                                height,
                                MIN_THUMB,
                            )
                            .map(|t| (t.top, t.height))
                            .or_else(|| {
                                relative_thumb(t.mode(), height, relative_drag)
                                    .map(|t| (t.top, t.height))
                            })
                        });
                        Prepared {
                            pinned,
                            marks,
                            snap,
                            map,
                            folded: {
                                let rows = folding.borrow().rows.clone();
                                (!rows.is_empty()).then(|| {
                                    let offset = handle.with_model(|m| m.display_offset());
                                    (rows, i32::try_from(offset).unwrap_or(0))
                                })
                            },
                            cell_w,
                            cell_h,
                            fg: pal.fg,
                            bg: pal.bg,
                            thumb,
                        }
                    },
                    move |bounds, prep, window, cx| {
                        PAINTS.fetch_add(1, Ordering::Relaxed);
                        let (cw, ch) = (prep.cell_w, prep.cell_h);
                        let color = rgb_to_hsla(prep.fg);
                        let under = rgb_to_hsla(prep.bg);
                        let thumb = prep.thumb;
                        let cells = (cw, ch);
                        let above = prep.pinned.as_ref().map_or(bounds, |(p, ..)| {
                            let text = p.text_rows() as f32 * ch + frac;
                            let height = px(text.min(p.top as f32 * ch));
                            Bounds::new(bounds.origin, size(bounds.size.width, height))
                        });
                        let box_top = prep.pinned.as_ref().map_or(bounds.bottom(), |(p, ..)| {
                            bounds.origin.y + px(p.top as f32 * ch)
                        });
                        // Takes text that comes as no key press: dictation, an IME, the emoji
                        // panel. The bounds are where their windows open.
                        let cursor = match &prep.pinned {
                            Some((_, rows, _)) => rows.cursor.map(|c| (c, box_top)),
                            None => prep.snap.cursor.map(|c| (c, bounds.origin.y)),
                        };
                        let caret = cursor.map_or(bounds.origin, |(c, top)| {
                            point(
                                bounds.origin.x + px(c.col as f32 * cw),
                                top + px(c.row as f32 * ch),
                            )
                        });
                        let caret = Bounds::new(caret, size(px(cw), px(ch)));
                        let at = caret.origin;
                        window.handle_input(&focus, ElementInputHandler::new(caret, input), cx);
                        paint_snapshot(
                            above,
                            &prep.snap,
                            &prep.marks,
                            cells,
                            prep.fg,
                            frac,
                            focused,
                            window,
                            cx,
                        );
                        let pinned = prep.pinned.as_ref().map(|(p, ..)| p);
                        let (mut scrolled, live) = split_link(link, link_pinned, pinned);
                        match &prep.folded {
                            Some((rows, offset)) => scrolled.retain_mut(|c| {
                                let line = FoldRow::Line(c.row - offset);
                                let at = rows.iter().position(|r| *r == Some(line));
                                at.and_then(|at| i32::try_from(at).ok())
                                    .map(|at| c.row = at)
                                    .is_some()
                            }),
                            None => {
                                for c in &mut scrolled {
                                    c.row = prep.map.row(c.row);
                                }
                            }
                        }
                        if let Some((_, rows, marks)) = &prep.pinned {
                            let area = Bounds::new(
                                point(bounds.origin.x, box_top),
                                size(bounds.size.width, bounds.bottom() - box_top),
                            );
                            window.paint_quad(fill(area, under));
                            paint_snapshot(
                                area, rows, marks, cells, prep.fg, 0.0, focused, window, cx,
                            );
                            let rule = Bounds::new(area.origin, size(area.size.width, px(1.0)));
                            window.paint_quad(fill(rule, Hsla { a: 0.28, ..color }));
                        }
                        paint_underline(above, &scrolled, cells, frac, color, window);
                        paint_underline(bounds, &live, cells, 0.0, color, window);
                        if !composing.is_empty() {
                            paint_composing(
                                bounds,
                                at,
                                px(ch),
                                composing,
                                color,
                                under,
                                window,
                                cx,
                            );
                        }
                        if let Some(thumb) = thumb {
                            paint_thumb(bounds, thumb, Hsla { a: alpha, ..color }, window);
                        }
                        if dragging {
                            follow_drag(view, window);
                        }
                    },
                )
                .size_full(),
            )
            .children(self.handle.with_model(|m| m.held()).then(|| held_chip(cx)))
            .children(self.menu.map(|pos| self.render_menu(pos, cx)));
        div()
            .relative()
            .size_full()
            .key_context("FindScope")
            .on_action(cx.listener(|v, a: &Find, w, cx| v.open_find(a, w, cx)))
            .child(terminal)
            .children(jump)
            .children(find_bar)
    }
}

impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.composed()..self.composed(),
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.composing.is_empty()).then(|| 0..self.composed())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.composing.clear();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composing.clear();
        match committed(text) {
            Committed::Nothing => cx.notify(),
            Committed::Typed(text) => self.send(text.as_bytes(), cx),
            Committed::Pasted(text) => {
                self.before_input();
                self.handle.paste(text);
                cx.notify();
            }
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        new_text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composing = new_text.to_owned();
        // The cursor it is drawn at must be in view.
        if !new_text.is_empty() {
            self.before_input();
        }
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        caret: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(caret)
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

/// How committed input text goes to the program.
#[derive(Debug, PartialEq, Eq)]
enum Committed<'a> {
    Nothing,
    Typed(&'a str),
    /// More than one line, or control characters: as a paste, so that no line runs by itself.
    Pasted(&'a str),
}

fn committed(text: &str) -> Committed<'_> {
    if text.is_empty() {
        Committed::Nothing
    } else if text.chars().any(char::is_control) {
        Committed::Pasted(text)
    } else {
        Committed::Typed(text)
    }
}

/// Says that a selection whose highlight a repaint took can still be copied. It takes no input.
fn held_chip(cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let key = if cfg!(target_os = "macos") {
        "Cmd+C"
    } else {
        "Ctrl+C"
    };
    let chip = div()
        .px(space::SM)
        .py(space::XS)
        .rounded(radius::MD)
        .border_1()
        .border_color(theme.border)
        .bg(theme.popover)
        .text_size(text::CAPTION)
        .text_color(theme.muted_foreground)
        .child(format!("Selection kept · {key} copies"));
    div()
        .absolute()
        .right(px(GUTTER))
        .bottom(space::XS)
        .child(motion::wipe_in("selection-kept", chip))
}

/// See [`TerminalView::relative_thumb`].
fn relative_thumb(mode: TermMode, track: f32, drag: f32) -> Option<RelativeThumb> {
    (mode.contains(TermMode::ALT_SCREEN) && mode.intersects(TermMode::MOUSE_MODE))
        .then(|| RelativeThumb::new(track, RELATIVE_THUMB, drag))
        .flatten()
}

/// Unfinished IME text: underlined, over the screen at the cursor, and moved left where it would
/// run past the right edge.
#[allow(clippy::too_many_arguments)]
fn paint_composing(
    bounds: Bounds<Pixels>,
    at: Point<Pixels>,
    height: Pixels,
    text: SharedString,
    color: Hsla,
    under: Hsla,
    window: &mut Window,
    cx: &mut App,
) {
    let run = TextRun {
        len: text.len(),
        font: font(SharedString::from(FONT_FAMILY)),
        color,
        background_color: None,
        underline: Some(UnderlineStyle {
            thickness: px(1.0),
            color: Some(color),
            wavy: false,
        }),
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(text, px(font_size(cx)), &[run], None);
    let x = at.x.min(bounds.right() - line.width).max(bounds.left());
    let origin = point(x, at.y);
    window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
        window.paint_quad(fill(Bounds::new(origin, size(line.width, height)), under));
        let _ = line.paint(origin, height, TextAlign::Left, None, window, cx);
    });
}

fn paint_thumb(
    bounds: Bounds<Pixels>,
    (top, height): (f32, f32),
    color: Hsla,
    window: &mut Window,
) {
    let x = bounds.origin.x + bounds.size.width - px((GUTTER + THUMB_WIDTH) / 2.0);
    let b = Bounds::new(
        point(x, bounds.origin.y + px(top)),
        size(px(THUMB_WIDTH), px(height)),
    );
    window.paint_quad(fill(b, color).corner_radii(px(THUMB_WIDTH / 2.0)));
}

/// Follows a thumb drag anywhere in the window, also once the pointer has left the terminal.
fn follow_drag(view: WeakEntity<TerminalView>, window: &mut Window) {
    let moved = view.clone();
    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
        if phase == DispatchPhase::Bubble {
            let _ = moved.update(cx, |v, cx| v.drag_scrollbar(ev, cx));
        }
    });
    window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
        if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
            let _ = view.update(cx, |v, cx| v.release_scrollbar(cx));
        }
    });
}

/// Underlines the path that a Ctrl+click would open.
fn paint_underline(
    bounds: Bounds<Pixels>,
    cells: &[CharCell],
    (cell_w, cell_h): (f32, f32),
    frac: f32,
    color: Hsla,
    window: &mut Window,
) {
    window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
        for c in cells {
            let origin = point(
                bounds.origin.x + px(cell_w * c.col as f32),
                bounds.origin.y + px(cell_h * (c.row + 1) as f32 + frac - 1.0),
            );
            let line = size(px(cell_w * c.width as f32), px(1.0));
            window.paint_quad(fill(Bounds::new(origin, line), color));
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn paint_snapshot(
    bounds: Bounds<Pixels>,
    snap: &Snapshot,
    marks: &[Mark],
    (cell_w, cell_h): (f32, f32),
    fg: Rgb,
    frac: f32,
    focused: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let found = cx.theme().primary;
    let (cw, ch) = (px(cell_w), px(cell_h));
    let fsize = px(font_size(cx));
    let mask = gpui::ContentMask { bounds };
    window.with_content_mask(Some(mask), |window| {
        let y_of = |row: i32| bounds.origin.y + ch * row as f32 + px(frac);
        let x_of = |col: usize| bounds.origin.x + cw * col as f32;
        for row in &snap.rows {
            for bg in &row.bgs {
                let b = Bounds::new(
                    point(x_of(bg.col), y_of(row.row)),
                    size(cw * bg.cells as f32, ch),
                );
                window.paint_quad(fill(b, rgb_to_hsla(bg.color)));
            }
        }
        for row in &snap.rows {
            if let Some((col, cells)) = row.selected {
                let b = Bounds::new(point(x_of(col), y_of(row.row)), size(cw * cells as f32, ch));
                let tint = Hsla {
                    a: 0.3,
                    ..rgb_to_hsla(fg)
                };
                window.paint_quad(fill(b, tint));
            }
        }
        for mark in marks {
            let b = Bounds::new(
                point(x_of(mark.col), y_of(mark.row)),
                size(cw * mark.cells as f32, ch),
            );
            let a = if mark.current { 0.7 } else { 0.28 };
            window.paint_quad(fill(b, Hsla { a, ..found }));
        }
        if let Some(cur) = snap.cursor {
            let b = Bounds::new(point(x_of(cur.col), y_of(cur.row)), size(cw, ch));
            let c = rgb_to_hsla(fg);
            match (focused, cur.shape) {
                (_, CursorShape::Hidden) => {}
                (true, CursorShape::Beam) => {
                    window.paint_quad(fill(Bounds::new(b.origin, size(px(2.0), ch)), c));
                }
                (true, CursorShape::Underline) => {
                    let o = point(b.origin.x, b.origin.y + ch - px(2.0));
                    window.paint_quad(fill(Bounds::new(o, size(cw, px(2.0))), c));
                }
                (true, _) => window.paint_quad(fill(b, Hsla { a: 0.7, ..c })),
                (false, _) => {
                    for edge in [
                        Bounds::new(b.origin, size(cw, px(1.0))),
                        Bounds::new(
                            point(b.origin.x, b.origin.y + ch - px(1.0)),
                            size(cw, px(1.0)),
                        ),
                        Bounds::new(b.origin, size(px(1.0), ch)),
                        Bounds::new(
                            point(b.origin.x + cw - px(1.0), b.origin.y),
                            size(px(1.0), ch),
                        ),
                    ] {
                        window.paint_quad(fill(edge, c));
                    }
                }
            }
        }
        for row in &snap.rows {
            for seg in &row.segs {
                let mut f = font(SharedString::from(FONT_FAMILY));
                if seg.bold {
                    f.weight = FontWeight::BOLD;
                }
                if seg.italic {
                    f.style = FontStyle::Italic;
                }
                let color = rgb_to_hsla(seg.fg);
                let run = TextRun {
                    len: seg.text.len(),
                    font: f,
                    color,
                    background_color: None,
                    underline: seg.underline.then_some(UnderlineStyle {
                        thickness: px(1.0),
                        color: Some(color),
                        wavy: false,
                    }),
                    strikethrough: seg.strike.then_some(StrikethroughStyle {
                        thickness: px(1.0),
                        color: Some(color),
                    }),
                };
                let force = if seg.wide { cw * 2.0 } else { cw };
                let line = window.text_system().shape_line(
                    SharedString::from(seg.text.clone()),
                    fsize,
                    &[run],
                    Some(force),
                );
                let _ = line.paint(
                    point(x_of(seg.col), y_of(row.row)),
                    ch,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{
        CharCell, Committed, GUTTER, MCell, Pinned, Pointed, committed, grid_size, split_link,
    };

    #[test]
    fn a_cell_in_the_pinned_prompt_reaches_the_program_as_a_live_one() {
        let cell = MCell { col: 4, row: 18 };
        let at = |pinned| {
            Pointed {
                cell,
                pinned,
                line_row: 18,
                blank: false,
                between: false,
                gap: None,
            }
            .on_screen()
        };
        assert_eq!((at(Some(3)).col, at(Some(3)).row), (4, 15));
        assert_eq!(at(None).row, 18);
    }

    #[test]
    fn the_scrolled_text_ends_where_the_pinned_rows_would_show_again() {
        let text_rows = |from, top, offset| {
            let live = from..from + 5;
            Pinned { live, top, offset }.text_rows()
        };
        assert_eq!(text_rows(14, 25, 3), 17, "a box above the bottom");
        assert_eq!(text_rows(14, 25, 20), 25);
        assert_eq!(text_rows(25, 25, 3), 25, "a box at the bottom");
    }

    /// The `empty` recording's box scrolled 3 lines: its rows are above where it is drawn.
    #[test]
    fn a_link_is_underlined_on_the_side_it_was_found_on() {
        let p = Pinned {
            live: 14..19,
            top: 25,
            offset: 3,
        };
        let cell = |row| CharCell {
            row,
            col: 0,
            width: 1,
        };
        let rows = |cells: Vec<CharCell>| cells.iter().map(|c| c.row).collect::<Vec<_>>();
        let (over, under) = split_link(vec![cell(18)], true, Some(&p));
        assert_eq!((rows(over), rows(under)), (vec![], vec![26]));
        let (over, under) = split_link(vec![cell(2)], false, Some(&p));
        assert_eq!((rows(over), rows(under)), (vec![2], vec![]));
    }

    /// Dictated or composed text is typed; with a line break it is pasted, so nothing runs.
    #[test]
    fn committed_text_never_presses_enter_by_itself() {
        assert_eq!(committed(""), Committed::Nothing);
        assert_eq!(
            committed("git status, caf\u{e9}"),
            Committed::Typed("git status, caf\u{e9}")
        );
        assert_eq!(committed("one\ntwo"), Committed::Pasted("one\ntwo"));
        assert_eq!(committed("\r"), Committed::Pasted("\r"));
    }

    /// At `let g = grid_size(0.0, 0.0, 10.0, 25.0);`: A view too small for one cell still gets a
    /// usable grid.
    #[test]
    fn a_larger_cell_gives_fewer_rows_and_columns() {
        let at = |w, h| {
            let g = grid_size(800.0 + GUTTER, 600.0, w, h);
            (g.cols, g.lines)
        };
        assert_eq!(at(8.0, 20.0), (100, 30));
        assert_eq!(at(10.0, 25.0), (80, 24));
        let g = grid_size(0.0, 0.0, 10.0, 25.0);
        assert_eq!((g.cols, g.lines), (2, 1));
    }
}
