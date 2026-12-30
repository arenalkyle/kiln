//! The Working Doc viewer: a markdown file rendered beside the terminals, with light edits in
//! place (toggle a checkbox, edit one paragraph, heading or list item). Each edit replaces
//! exactly one source range through [`DocFile`]; the rest of the file stays byte-identical. The
//! file is polled for external changes and reloaded.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, ClickEvent, Context, EventEmitter, FocusHandle, Focusable, IntoElement,
    KeyDownEvent, Render, SharedString, Subscription, Window, div, prelude::*,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{InputEvent, Textarea, TextareaState};
use gpui_component::scroll::ScrollableElement;
use gpui_component::{ActiveTheme, Sizable};
use kiln_core::md::Doc;
use kiln_core::pathref;
use kiln_core::workdoc::{DocFile, stamp_of};

use crate::file_view::FileEvent;
use crate::markdown::{DocAction, DocRender, OnAction, OnDiagram, OnLink, Target, render_doc};
use crate::motion::{pulse, wipe_in};
use crate::sidebar::open_in_default_app;
use crate::terminal_view::OpenPath;
use crate::tokens::{HIT_TARGET, radius, space, text};
use crate::ui::Pulses;
use crate::ui::paint_probe;

const POLL: Duration = Duration::from_millis(500);

pub struct DocView {
    path: PathBuf,
    file: Option<DocFile>,
    error: Option<String>,
    editing: Option<Target>,
    /// The editor, created at the first render that needs it (it needs the window).
    input: Option<gpui::Entity<TextareaState>>,
    input_sub: Option<Subscription>,
    /// The source text the editor opened with.
    original: String,
    /// The editor holds text that differs from `original`.
    dirty: bool,
    /// The "unsaved changes" choice is showing.
    asking: bool,
    /// Text for the editor, set at the next render (it needs the window).
    pending: Option<String>,
    focus_input: bool,
    pulses: Pulses,
    link_clicked: Rc<Cell<bool>>,
    focus: FocusHandle,
}

impl DocView {
    pub fn new(path: &Path, cx: &mut Context<Self>) -> Self {
        let (file, error) = match DocFile::open(path) {
            Ok(f) => (Some(f), None),
            Err(e) => (None, Some(e.to_string())),
        };
        let mut this = Self {
            path: path.to_path_buf(),
            file,
            error,
            editing: None,
            input: None,
            input_sub: None,
            original: String::new(),
            dirty: false,
            asking: false,
            pending: None,
            focus_input: false,
            pulses: Pulses::default(),
            link_clicked: Rc::default(),
            focus: cx.focus_handle(),
        };
        this.start_polling(cx);
        this
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn doc(&self) -> Option<&Doc> {
        self.file.as_ref().map(DocFile::doc)
    }

    pub fn text(&self) -> &str {
        self.file.as_ref().map_or("", DocFile::text)
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The editor's text while it has unsaved changes.
    pub fn unsaved_text(&self, cx: &App) -> Option<String> {
        let input = self.input.as_ref().filter(|_| self.dirty)?;
        Some(input.read(cx).value().to_string())
    }

    /// Whether the "unsaved changes" choice is up.
    pub fn asking(&self) -> bool {
        self.asking
    }

    /// Shows the "unsaved changes" choice.
    pub fn ask_close(&mut self, cx: &mut Context<Self>) {
        self.asking = true;
        cx.notify();
    }

    fn set_dirty(&mut self, dirty: bool, cx: &mut Context<Self>) {
        self.asking &= dirty;
        if self.dirty != dirty {
            self.dirty = dirty;
            cx.emit(FileEvent::DirtyChanged(dirty));
            cx.notify();
        }
    }

    /// At `let Some(input) = self.input.as_ref().filter(|_| …`: `pending` means the editor does not
    /// have this edit's text yet.
    fn refresh_dirty(&mut self, cx: &mut Context<Self>) {
        let Some(input) = self.input.as_ref().filter(|_| self.pending.is_none()) else {
            return;
        };
        let dirty = self.editing.is_some() && input.read(cx).value() != self.original.as_str();
        self.set_dirty(dirty, cx);
    }

    fn save_and_close(&mut self, cx: &mut Context<Self>) {
        self.asking = false;
        self.save_edit(cx);
        if !self.dirty {
            cx.emit(FileEvent::Close);
        }
    }

    fn discard_and_close(&mut self, cx: &mut Context<Self>) {
        self.cancel_edit(cx);
        cx.emit(FileEvent::Close);
    }

    fn start_polling(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let Ok((path, stamp)) = this.update(cx, |v, _| {
                    (v.path.clone(), v.file.as_ref().and_then(DocFile::stamp))
                }) else {
                    break;
                };
                let now = cx
                    .background_executor()
                    .spawn(async move { stamp_of(&path) })
                    .await;
                if now != stamp && this.update(cx, |v, cx| v.external_change(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// The file changed (or appeared or vanished) outside the viewer: reload it.
    fn external_change(&mut self, cx: &mut Context<Self>) {
        let discarded = self.editing.take().is_some();
        self.set_dirty(false, cx);
        match DocFile::open(&self.path) {
            Ok(f) => {
                self.file = Some(f);
                self.error = discarded
                    .then(|| "The file changed on disk; your unsaved edit was discarded.".into());
            }
            Err(e) => {
                self.file = None;
                self.error = Some(e.to_string());
            }
        }
        cx.notify();
    }

    fn file_mut(&mut self) -> Result<&mut DocFile, String> {
        self.file
            .as_mut()
            .ok_or_else(|| "the file is not loaded".to_owned())
    }

    fn finish(&mut self, result: Result<(), String>, cx: &mut Context<Self>) -> bool {
        let ok = result.is_ok();
        self.error = result.err();
        if ok {
            self.editing = None;
            self.set_dirty(false, cx);
            self.pulses.fire("saved");
        }
        cx.notify();
        ok
    }

    /// Flips the checkbox of item `item` in list `block`.
    pub fn toggle(&mut self, block: usize, item: usize, cx: &mut Context<Self>) -> bool {
        let r = self
            .file_mut()
            .and_then(|f| f.toggle_item(block, item).map_err(|e| e.to_string()));
        self.finish(r, cx)
    }

    /// Replaces the source of paragraph or heading `block` with `text` (the view-model path of
    /// a block edit).
    pub fn edit_block_text(&mut self, block: usize, text: &str, cx: &mut Context<Self>) -> bool {
        let r = self
            .file_mut()
            .and_then(|f| f.replace_block(block, text).map_err(|e| e.to_string()));
        self.finish(r, cx)
    }

    /// Replaces the text of item `item` in list `block`.
    pub fn edit_item_text(
        &mut self,
        block: usize,
        item: usize,
        text: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let r = self
            .file_mut()
            .and_then(|f| f.replace_item(block, item, text).map_err(|e| e.to_string()));
        self.finish(r, cx)
    }

    /// Starts editing `target`: the editor opens with its source text.
    pub fn begin_edit(&mut self, target: Target, cx: &mut Context<Self>) {
        let Some(doc) = self.doc() else { return };
        let text = match target {
            Target::Block(b) => doc.block_source(b),
            Target::Item(b, i) => doc.item_source(b, i),
        };
        let Some(text) = text else { return };
        self.set_dirty(false, cx);
        self.editing = Some(target);
        self.original = text.clone();
        self.pending = Some(text);
        self.focus_input = true;
        self.error = None;
        cx.notify();
    }

    pub fn cancel_edit(&mut self, cx: &mut Context<Self>) {
        if self.editing.take().is_some() {
            self.set_dirty(false, cx);
            cx.notify();
        }
    }

    /// Writes the editor's text into the file.
    pub fn save_edit(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.editing else { return };
        let Some(input) = &self.input else { return };
        let text = input.read(cx).value().to_string();
        match target {
            Target::Block(b) => self.edit_block_text(b, &text, cx),
            Target::Item(b, i) => self.edit_item_text(b, i, &text, cx),
        };
    }

    fn act(&mut self, action: DocAction, cx: &mut Context<Self>) {
        match action {
            DocAction::Edit(t) => self.begin_edit(t, cx),
            DocAction::Toggle(b, i) => {
                self.toggle(b, i, cx);
            }
        }
    }

    fn open_in_editor(&mut self, cx: &mut Context<Self>) {
        self.error = open_in_default_app(&self.path)
            .err()
            .map(|e| format!("Could not open the file: {e}"));
        cx.notify();
    }

    /// Opens the file a link names, beside the document, when it exists.
    fn diagram_handler(&self, cx: &mut Context<Self>) -> OnDiagram {
        let this = cx.entity();
        Rc::new(move |source: &str, cx: &mut App| {
            let dark = cx.theme().is_dark();
            if let Err(e) = crate::webview::open_diagram(source, dark) {
                this.update(cx, |v, cx| {
                    v.error = Some(e);
                    cx.notify();
                });
            }
        })
    }

    fn link_handler(&self, cx: &mut Context<Self>) -> OnLink {
        let this = cx.entity();
        let base = self
            .path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        Rc::new(move |url: &str, cx: &mut App| {
            if let Some((path, line)) = pathref::resolve_link(url, &base) {
                let target = OpenPath {
                    path,
                    line,
                    column: None,
                };
                this.update(cx, |_, cx| cx.emit(target));
            }
        })
    }

    fn open_as_file(&mut self, cx: &mut Context<Self>) {
        cx.emit(OpenSource(self.path.clone()));
    }

    fn close_prompt(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let button = |id: &'static str, label: &'static str| {
            Button::new(id).small().h(HIT_TARGET).label(label)
        };
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(space::XS)
            .px(space::SM)
            .py(space::XS)
            .border_b_1()
            .border_color(theme.warning)
            .child(
                div()
                    .flex_1()
                    .text_size(text::SMALL)
                    .child("Save the changes before closing?"),
            )
            .child(
                button("doc-close-save", "Save")
                    .primary()
                    .on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.save_and_close(cx))),
            )
            .child(
                button("doc-close-cancel", "Cancel")
                    .ghost()
                    .on_click(cx.listener(|v, _: &ClickEvent, _, cx| {
                        v.asking = false;
                        cx.notify();
                    })),
            )
            .child(
                button("doc-close-discard", "Discard")
                    .ghost()
                    .ml(space::DESTRUCTIVE)
                    .on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.discard_and_close(cx))),
            )
            .into_any_element()
    }

    fn editor(&self, input: &gpui::Entity<TextareaState>, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        div()
            .flex()
            .flex_col()
            .gap(space::XS)
            .p(space::XS)
            .border_1()
            .border_color(theme.primary)
            .rounded(radius::SM)
            .child(Textarea::new(input))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(space::XS)
                    .child(
                        Button::new("doc-save")
                            .small()
                            .h(HIT_TARGET)
                            .primary()
                            .label("Save")
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.save_edit(cx)),
                            ),
                    )
                    .child(
                        Button::new("doc-cancel")
                            .small()
                            .h(HIT_TARGET)
                            .ghost()
                            .label("Cancel")
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.cancel_edit(cx)),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("Ctrl+Enter saves, Esc cancels"),
                    ),
            )
            .into_any_element()
    }
}

/// "Open as file": the document's source.
pub struct OpenSource(pub PathBuf);

impl EventEmitter<OpenPath> for DocView {}
impl EventEmitter<OpenSource> for DocView {}
impl EventEmitter<FileEvent> for DocView {}

impl Focusable for DocView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DocView {
    /// At `(Some(t), Some(input)) =>`: The editor is uncovered where the block was.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.editing.is_some() && self.input.is_none() {
            let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 14));
            self.input_sub = Some(cx.subscribe(&input, |v, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    v.refresh_dirty(cx);
                }
            }));
            self.input = Some(input);
        }
        if let Some(input) = self.input.clone() {
            if let Some(text) = self.pending.take() {
                input.update(cx, |s, cx| s.set_value(text, window, cx));
            }
            if std::mem::take(&mut self.focus_input) {
                input.update(cx, |s, cx| s.focus(window, cx));
            }
        }
        let theme = cx.theme().clone();
        let name = self
            .path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let this = cx.entity();
        let on_action: OnAction = Rc::new(move |a, _, cx| {
            this.update(cx, |v, cx| v.act(a, cx));
        });
        let editing = match (self.editing, self.input.clone()) {
            (Some(t), Some(input)) => {
                let editor = self.editor(&input, cx);
                Some((t, wipe_in("doc-editor", editor).into_any_element()))
            }
            _ => None,
        };
        let id = format!("doc-{}", self.path.display());
        let body = match &self.file {
            Some(f) => {
                let mut r = DocRender {
                    theme: &theme,
                    id: &id,
                    link_clicked: self.link_clicked.clone(),
                    checks: None,
                    on_action: Some(on_action),
                    on_link: Some(self.link_handler(cx)),
                    on_diagram: Some(self.diagram_handler(cx)),
                    editing,
                    dir: self.path.parent(),
                    selectable: false,
                };
                render_doc(f.doc(), &mut r).into_any_element()
            }
            None => div().into_any_element(),
        };
        let mut col = div()
            .id("doc-body")
            .flex_1()
            .min_h_0()
            .p(space::MD)
            .child(body);
        if self
            .file
            .as_ref()
            .is_some_and(|f| f.doc().blocks.is_empty())
        {
            col = col.child(
                div()
                    .text_color(theme.muted_foreground)
                    .child("This document is empty. Use Open in editor to write it."),
            );
        }
        div()
            .id(SharedString::from(format!(
                "docview-{}",
                self.path.display()
            )))
            .key_context("DocView")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if this.editing.is_none() {
                    return;
                }
                let k = &ev.keystroke;
                if k.key == "escape" {
                    this.cancel_edit(cx);
                } else if k.key == "enter" && (k.modifiers.control || k.modifiers.platform) {
                    this.save_edit(cx);
                }
            }))
            .relative()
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
                    .px(space::SM)
                    .py(space::XS)
                    .border_b_1()
                    .border_color(theme.border)
                    .relative()
                    .children(pulse(
                        "doc-saved",
                        self.pulses.count("saved"),
                        theme.success,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(text::SMALL)
                            .child(name),
                    )
                    .child(
                        Button::new("doc-open-file")
                            .small()
                            .h(HIT_TARGET)
                            .ghost()
                            .label("Open as file")
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.open_as_file(cx)),
                            ),
                    )
                    .child(
                        Button::new("doc-open-editor")
                            .small()
                            .h(HIT_TARGET)
                            .ghost()
                            .label("Open in editor")
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.open_in_editor(cx)),
                            ),
                    ),
            )
            .children(self.asking.then(|| self.close_prompt(cx)))
            .children(self.error.clone().map(|e| {
                div()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .text_color(theme.danger)
                    .child(e)
            }))
            .child(col.overflow_y_scrollbar().scroll_bounce(true))
            .child(paint_probe("doc"))
    }
}
