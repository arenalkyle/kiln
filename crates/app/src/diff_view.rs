//! The diff tab (7.2): one file's unified patch beside the terminals, with line numbers, +/-
//! colouring, hunk headers and unchanged context collapsed behind "expand". The patch is loaded
//! off the UI thread, parsed and turned into rows by `kiln-core` ([`kiln_core::git::patch`]);
//! only the visible rows are painted, so a patch of tens of thousands of lines scrolls smoothly.
//! A patch that is "so far" (a running Session) reloads every few seconds while the tab shows.

use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, ClickEvent, Context, FocusHandle, Focusable, Hsla, IntoElement, Render,
    SharedString, UniformListScrollHandle, WeakEntity, Window, div, prelude::*, px, uniform_list,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{ActiveTheme, Sizable, Theme};
use kiln_core::git::overview::{PatchLoad, load_patch, load_range_patch};
use kiln_core::git::patch::{self, FilePatch, GapId, LineKind, Row};
use kiln_core::index::Index;
use kiln_core::layout::DiffTarget;
use kiln_core::{Dirs, Workspace};

use crate::motion::busy_after;
use crate::terminal_area::TerminalArea;
use crate::tokens::{HIT_TARGET, space, text};
use crate::ui::paint_probe;

const ROW_HEIGHT: f32 = 20.0;
/// A "so far" patch reloads this often while its tab is painted.
pub const LIVE_REFRESH: Duration = Duration::from_secs(5);
/// Width of one monospace character at the diff's text size.
const CHAR_W: f32 = 7.2;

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

/// One painted row of a patch, shared with the diff sidebar's unfolded files.
pub(crate) fn patch_row(
    id: (&'static str, usize),
    patch: &FilePatch,
    row: Row,
    height: f32,
    theme: &Theme,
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
    let num_w = px(CHAR_W * patch::number_width(patch) as f32 + 10.0);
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
            let (bg, marker, color): (Option<Hsla>, &str, Hsla) = match l.kind {
                LineKind::Added => (Some(theme.success.opacity(0.18)), "+", theme.success),
                LineKind::Removed => (Some(theme.danger.opacity(0.18)), "-", theme.danger),
                LineKind::Context => (None, " ", theme.foreground),
                LineKind::NoNewline => (None, "\\", theme.muted_foreground),
            };
            let num = |n: Option<u32>| {
                div()
                    .flex_none()
                    .w(num_w)
                    .pr_1()
                    .text_right()
                    .text_color(theme.muted_foreground)
                    .child(n.map_or_else(String::new, |n| n.to_string()))
            };
            let text = if l.kind == LineKind::NoNewline {
                "No newline at end of file".to_owned()
            } else {
                l.text.replace('\t', "    ")
            };
            let mut row = base;
            if let Some(bg) = bg {
                row = row.bg(bg);
            }
            row.child(num(l.old_no))
                .child(num(l.new_no))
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
                        .text_color(color)
                        .child(text),
                )
                .into_any_element()
        }
    }
}

pub struct DiffView {
    target: DiffTarget,
    ws: Option<Workspace>,
    dirs: Dirs,
    area: WeakEntity<TerminalArea>,
    state: ViewState,
    rows: Vec<Row>,
    expanded: HashSet<GapId>,
    scroll: UniformListScrollHandle,
    loading: bool,
    loaded_at: Option<Instant>,
    painted_at: Option<Instant>,
    notice: Option<String>,
    focus: FocusHandle,
}

fn load(ws: &Workspace, dirs: &Dirs, target: &DiffTarget) -> Result<PatchLoad, String> {
    // A repository diff needs git only, not the Session index.
    if let Some(load) = load_range_patch(target).map_err(|e| e.to_string())? {
        return Ok(load);
    }
    let index = Index::open(ws, dirs).map_err(|e| e.to_string())?;
    load_patch(&index, target).map_err(|e| e.to_string())
}

impl DiffView {
    pub fn new(
        target: DiffTarget,
        ws: Option<Workspace>,
        dirs: Dirs,
        area: WeakEntity<TerminalArea>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            target,
            ws,
            dirs,
            area,
            state: ViewState::Loading,
            rows: Vec::new(),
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

    fn apply(&mut self, result: Result<PatchLoad, String>, cx: &mut Context<Self>) {
        self.loading = false;
        self.loaded_at = Some(Instant::now());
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
        cx.notify();
    }

    fn rebuild_rows(&mut self) {
        self.rows = match &self.state {
            ViewState::Ready(l) => patch::rows(&l.patch, &self.expanded),
            _ => Vec::new(),
        };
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

    fn render_row(&self, ix: usize, loaded: &Loaded, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        match self.rows[ix] {
            // The target reaches over the plain lines around the row.
            Row::Gap { hunk, line, .. } => div()
                .relative()
                .child(patch_row(
                    ("gap", ix),
                    &loaded.patch,
                    self.rows[ix],
                    ROW_HEIGHT,
                    &theme,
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
            row => patch_row(("row", ix), &loaded.patch, row, ROW_HEIGHT, &theme),
        }
    }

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
        let count = self.rows.len();
        uniform_list(
            "diff-rows",
            count,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                range
                    .map(|ix| this.render_row(ix, &loaded, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full()
        .into_any_element()
    }
}

impl Focusable for DiffView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DiffView {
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
        head = head.child(
            Button::new("diff-open-file")
                .small()
                .h(HIT_TARGET)
                .ghost()
                .label("Open file")
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open_file(cx))),
        );
        let body = self.render_body(cx);
        div()
            .id(SharedString::from(format!(
                "diffview-{}",
                self.target.title()
            )))
            .key_context("DiffView")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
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
