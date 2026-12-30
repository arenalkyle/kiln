//! A File tab: one text file in a code editor, saved with Ctrl/Cmd+S, markdown shown formatted
//! or raw, and "Open in external editor". Loading and saving (`kiln_core::textfile`) run off
//! the UI thread. The file is read again when it changes on disk; unsaved edits are never
//! overwritten without asking.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, KeyBinding, Pixels, Point, Render, SharedString, Subscription, Window, WindowId,
    actions, div, prelude::*, px, relative,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Editor, EditorState, InputEvent, Position};
use gpui_component::scroll::ScrollableElement;
use gpui_component::{ActiveTheme, Disableable, IconName, Selectable, Sizable};
use kiln_core::md::Doc;
use kiln_core::pathref;
use kiln_core::textfile::{self, Loaded, Saved, TextFile};
use kiln_core::workdoc::{Stamp, stamp_of};
use kiln_core::{Dirs, Settings};

use crate::image_view::{self, Picture};
use crate::markdown::{DocRender, OnDiagram, OnLink, render_doc};
use crate::motion::{pulse, wipe_in};
use crate::terminal_view::OpenPath;
use crate::tokens::{HIT_TARGET, space, text};
use crate::ui::{Pulses, paint_probe};

actions!(kiln_file, [SaveFile, ToggleFormatted]);

const POLL: Duration = Duration::from_millis(500);

/// The formatted view is parsed on the UI thread and all of it is laid out on every frame, so
/// larger files are shown raw only.
const FORMAT_CAP: usize = 256 * 1024;

pub fn bind_keys(cx: &mut App) {
    let (save, toggle) = if cfg!(target_os = "macos") {
        ("cmd-s", "cmd-shift-m")
    } else {
        ("ctrl-s", "ctrl-shift-m")
    };
    cx.bind_keys([
        KeyBinding::new(save, SaveFile, Some("FileView")),
        KeyBinding::new(toggle, ToggleFormatted, Some("FileView")),
    ]);
}

/// What the tab tells the terminal area.
pub enum FileEvent {
    /// The unsaved marker appeared or went.
    DirtyChanged(bool),
    /// Close the tab now: the edits are saved or were discarded.
    Close,
    /// A file link in formatted markdown.
    Open(OpenPath),
}

/// A choice the tab is waiting for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prompt {
    /// Closing with unsaved changes.
    Close,
    /// The file on disk differs from what was read.
    Changed,
    /// The file is gone from disk.
    Missing,
}

enum State {
    Loading,
    Text(TextFile),
    /// Not edited here: `picture` holds it.
    Image,
    /// Why the file cannot be edited here.
    Unreadable(String),
}

pub struct FileView {
    path: PathBuf,
    dirs: Dirs,
    state: State,
    /// Created at the first render that has text (it needs the window).
    editor: Option<Entity<EditorState>>,
    editor_window: Option<WindowId>,
    editor_sub: Option<Subscription>,
    /// Text for the editor, set at the next render.
    pending: Option<String>,
    focus_pending: bool,
    dirty: bool,
    /// Markdown is shown formatted, and an SVG as its picture, not as the source.
    formatted: bool,
    /// The image of a picture file.
    picture: Option<Result<Picture, String>>,
    /// Counts the loads of `picture`, so that a slow one does not replace a later one.
    picture_load: u64,
    /// The picture is at full size, not fitted to the pane.
    full: bool,
    /// What the formatted view shows: the editor's text, unsaved edits included.
    doc: Option<Doc>,
    /// The cursor and scroll position to give the editor back after a reload.
    keep: Option<(Position, Point<Pixels>)>,
    /// Where the top of the formatted text was last painted.
    #[cfg(test)]
    doc_top: Rc<Cell<Pixels>>,
    prompt: Option<Prompt>,
    saving: bool,
    close_after_save: bool,
    /// Where to put the cursor once the editor has the text.
    goto: Option<Position>,
    stamp: Option<Stamp>,
    error: Option<String>,
    pulses: Pulses,
    focus: FocusHandle,
}

impl EventEmitter<FileEvent> for FileView {}

fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"))
}

/// The highlighter's name for `path`: the extension, else the file name (`Makefile`).
fn language(path: &Path) -> String {
    path.extension()
        .or_else(|| path.file_name())
        .map_or_else(String::new, |s| s.to_string_lossy().to_lowercase())
}

fn unreadable(loaded: &Loaded) -> Option<String> {
    match loaded {
        Loaded::Text(_) => None,
        Loaded::TooLarge(size) => Some(format!(
            "This file is too large to edit here ({:.1} MB).",
            *size as f64 / 1_000_000.0
        )),
        Loaded::Binary => Some("This is a binary file.".into()),
        Loaded::NotUtf8 => Some("This file is not UTF-8 text.".into()),
    }
}

impl FileView {
    pub fn new(path: &Path, dirs: Dirs, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            path: path.to_path_buf(),
            dirs,
            state: State::Loading,
            editor: None,
            editor_window: None,
            editor_sub: None,
            pending: None,
            focus_pending: true,
            dirty: false,
            formatted: is_markdown(path) || image_view::is_svg(path),
            picture: None,
            picture_load: 0,
            full: false,
            doc: None,
            keep: None,
            #[cfg(test)]
            doc_top: Rc::default(),
            prompt: None,
            saving: false,
            close_after_save: false,
            stamp: None,
            goto: None,
            error: None,
            pulses: Pulses::default(),
            focus: cx.focus_handle(),
        };
        this.reload(cx);
        this.start_polling(cx);
        cx.on_release(|v, cx| {
            if let Some(Ok(p)) = v.picture.take() {
                cx.drop_image(p.data, None);
            }
        })
        .detach();
        this
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// The editor's text while it has unsaved changes.
    ///
    /// At `self.pending.clone().or_else(|| self.text(cx))`: `pending` holds the text while the
    /// editor moves to another window.
    pub fn unsaved_text(&self, cx: &App) -> Option<String> {
        if !self.dirty {
            return None;
        }
        self.pending.clone().or_else(|| self.text(cx))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn prompt(&self) -> Option<Prompt> {
        self.prompt
    }

    /// The editor's text, once the file is loaded into it.
    pub fn text(&self, cx: &App) -> Option<String> {
        if self.pending.is_some() {
            return None;
        }
        Some(self.editor.as_ref()?.read(cx).value().to_string())
    }

    /// Replaces the editor's text as an edit would.
    pub fn set_text(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else {
            return;
        };
        let value = value.to_owned();
        editor.update(cx, |s, cx| s.replace_all(value, window, cx));
        self.refresh_dirty(cx);
    }

    /// Puts the cursor at `line` and `column` (1-based) once the text is there.
    ///
    /// At `self.formatted = false;`: Lines are those of the source.
    pub fn goto(&mut self, line: u32, column: u32, cx: &mut Context<Self>) {
        self.goto = Some(Position::new(
            line.saturating_sub(1),
            column.saturating_sub(1),
        ));
        self.formatted = false;
        self.doc = None;
        self.focus_pending = true;
        cx.notify();
    }

    pub fn request_focus(&mut self, cx: &mut Context<Self>) {
        self.focus_pending = true;
        cx.notify();
    }

    fn set_dirty(&mut self, dirty: bool, cx: &mut Context<Self>) {
        if self.dirty != dirty {
            self.dirty = dirty;
            cx.emit(FileEvent::DirtyChanged(dirty));
            cx.notify();
        }
    }

    fn refresh_dirty(&mut self, cx: &mut Context<Self>) {
        let dirty = match (&self.state, self.text(cx)) {
            (State::Text(file), Some(now)) => now != file.text,
            _ => return,
        };
        self.set_dirty(dirty, cx);
        if self.formatted {
            self.show_doc(cx);
        }
    }

    /// Whether there is a formatted view beside the source.
    fn has_preview(&self) -> bool {
        is_markdown(&self.path) || image_view::is_svg(&self.path)
    }

    /// Decodes the picture off the UI thread: from `source` when given, else from the file.
    fn load_picture(&mut self, source: Option<String>, cx: &mut Context<Self>) {
        self.picture_load += 1;
        let load = self.picture_load;
        let path = self.path.clone();
        let svg = cx.svg_renderer();
        cx.spawn(async move |this, cx| {
            let picture = cx
                .background_executor()
                .spawn(async move {
                    match source {
                        Some(text) => image_view::decode(text.as_bytes(), true, &svg),
                        None => image_view::load(&path, &svg),
                    }
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                if v.picture_load != load {
                    return;
                }
                if let Some(Ok(old)) = v.picture.replace(picture) {
                    cx.drop_image(old.data, None);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Parses the text as it stands for the formatted view.
    fn show_doc(&mut self, cx: &mut Context<Self>) {
        let State::Text(file) = &self.state else {
            return;
        };
        let text = self.pending.clone().or_else(|| self.text(cx));
        let text = text.as_deref().unwrap_or(&file.text);
        if image_view::is_svg(&self.path) {
            let text = text.to_owned();
            self.load_picture(Some(text), cx);
        } else if text.len() > FORMAT_CAP {
            self.formatted = false;
            self.doc = None;
        } else {
            self.doc = Some(Doc::parse(text));
        }
        cx.notify();
    }

    /// Reads the file again, discarding edits.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let path = self.path.clone();
        if image_view::is_raster(&path) {
            self.stamp = stamp_of(&path);
            self.state = State::Image;
            self.load_picture(None, cx);
            return;
        }
        cx.spawn(async move |this, cx| {
            let (stamp, loaded) = cx
                .background_executor()
                .spawn(async move { (stamp_of(&path), textfile::load(&path)) })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.stamp = stamp;
                v.apply(loaded, cx);
            });
        })
        .detach();
    }

    /// At `if let (Some(editor), None) = (&self.editor, …`: With text still pending, the editor
    /// does not yet hold the position to keep.
    ///
    /// At `if is_markdown(&self.path) && file.text.len() > …`: The next render parses it, once the
    /// editor has the text.
    ///
    /// At `if image_view::is_svg(&self.path)`: An SVG too large or odd to edit can still be seen.
    fn apply(&mut self, loaded: kiln_core::Result<Loaded>, cx: &mut Context<Self>) {
        self.prompt = None;
        self.error = None;
        if let (Some(editor), None) = (&self.editor, &self.pending) {
            let editor = editor.read(cx);
            self.keep = Some((editor.cursor_position(), editor.scroll_offset()));
        }
        match loaded {
            Ok(Loaded::Text(file)) => {
                self.pending = Some(file.text.clone());
                if is_markdown(&self.path) && file.text.len() > FORMAT_CAP {
                    self.formatted = false;
                    self.doc = None;
                }
                self.state = State::Text(file);
            }
            Ok(other) => {
                self.keep = None;
                self.editor = None;
                self.state = State::Unreadable(unreadable(&other).unwrap_or_default());
                if image_view::is_svg(&self.path) {
                    self.state = State::Image;
                    self.load_picture(None, cx);
                }
            }
            Err(e) => {
                self.keep = None;
                self.editor = None;
                self.state = State::Unreadable(e.to_string());
            }
        }
        self.set_dirty(false, cx);
        cx.notify();
    }

    fn start_polling(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut waiting = None;
            loop {
                cx.background_executor().timer(POLL).await;
                let Ok((path, stamp)) = this.update(cx, |v, _| (v.path.clone(), v.stamp)) else {
                    break;
                };
                let seen = path.clone();
                let now = cx
                    .background_executor()
                    .spawn(async move { stamp_of(&seen) })
                    .await;
                if !settled(&mut waiting, stamp, now) {
                    continue;
                }
                if image_view::is_raster(&path) {
                    let shown = this.update(cx, |v, cx| {
                        v.stamp = now;
                        v.load_picture(None, cx);
                    });
                    if shown.is_err() {
                        break;
                    }
                    continue;
                }
                let loaded = cx
                    .background_executor()
                    .spawn(async move { textfile::load(&path) })
                    .await;
                if this
                    .update(cx, |v, cx| v.disk_changed(now, loaded, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    /// The file's time or size changed: reload it, or ask when there are edits to lose.
    ///
    /// At `if loaded.is_err() && stamp.is_some() && …`: A writer can hold the file for a moment:
    /// keep what is shown and try again.
    ///
    /// At `Ok(Loaded::Text(new)) if new.disk == file.disk =>`: Back as it was read: nothing to ask
    /// about any more.
    fn disk_changed(
        &mut self,
        stamp: Option<Stamp>,
        loaded: kiln_core::Result<Loaded>,
        cx: &mut Context<Self>,
    ) {
        if self.saving {
            return;
        }
        if loaded.is_err() && stamp.is_some() && matches!(self.state, State::Text(_)) {
            return;
        }
        self.stamp = stamp;
        let State::Text(file) = &self.state else {
            self.apply(loaded, cx);
            return;
        };
        match &loaded {
            Ok(Loaded::Text(new)) if new.disk == file.disk => {
                if matches!(self.prompt, Some(Prompt::Changed | Prompt::Missing)) {
                    self.dismiss(cx);
                }
            }
            _ if stamp.is_none() => {
                self.prompt = Some(Prompt::Missing);
                cx.notify();
            }
            _ if self.dirty => {
                self.prompt = Some(Prompt::Changed);
                cx.notify();
            }
            _ => self.apply(loaded, cx),
        }
    }

    /// Writes the editor's text. Without `force`, only while the file is as it was read.
    ///
    /// At `v.refresh_dirty(cx);`: The user may have typed while the file was written.
    pub fn save(&mut self, force: bool, cx: &mut Context<Self>) {
        if self.saving || (!force && !self.dirty) {
            return;
        }
        let Some(buffer) = self.text(cx) else { return };
        let State::Text(file) = &self.state else {
            return;
        };
        let bytes = textfile::encode(&buffer, file.bom, file.ending);
        let expected = (!force).then(|| file.disk.clone());
        let path = self.path.clone();
        self.saving = true;
        self.prompt = None;
        self.error = None;
        cx.spawn(async move |this, cx| {
            let (result, stamp, bytes) = cx
                .background_executor()
                .spawn(async move {
                    let result = textfile::save(&path, &bytes, expected.as_deref());
                    (result, stamp_of(&path), bytes)
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.saving = false;
                let close = std::mem::take(&mut v.close_after_save);
                match result {
                    Ok(Saved::Written) => {
                        v.stamp = stamp;
                        if let State::Text(file) = &mut v.state {
                            file.text = buffer;
                            file.disk = bytes;
                        }
                        v.pulses.fire("saved");
                        v.refresh_dirty(cx);
                        if close && !v.dirty {
                            cx.emit(FileEvent::Close);
                        }
                    }
                    Ok(Saved::Changed) => v.prompt = Some(Prompt::Changed),
                    Ok(Saved::Missing) => v.prompt = Some(Prompt::Missing),
                    Err(e) => v.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows the "unsaved changes" choice.
    pub fn ask_close(&mut self, cx: &mut Context<Self>) {
        self.prompt = Some(Prompt::Close);
        cx.notify();
    }

    /// The header's `x`: asks first when there are unsaved edits.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.dirty {
            self.ask_close(cx);
        } else {
            cx.emit(FileEvent::Close);
        }
    }

    pub fn save_and_close(&mut self, cx: &mut Context<Self>) {
        self.close_after_save = true;
        self.save(false, cx);
    }

    pub fn discard_and_close(&mut self, cx: &mut Context<Self>) {
        self.prompt = None;
        self.set_dirty(false, cx);
        cx.emit(FileEvent::Close);
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.prompt = None;
        cx.notify();
    }

    /// The Formatted and Raw switch of a markdown file.
    pub fn set_formatted(&mut self, formatted: bool, cx: &mut Context<Self>) {
        self.formatted = formatted && self.has_preview() && !self.too_large_to_format(cx);
        self.doc = None;
        if self.formatted {
            self.show_doc(cx);
        }
        self.focus_pending = true;
        cx.notify();
    }

    fn too_large_to_format(&self, cx: &App) -> bool {
        let State::Text(file) = &self.state else {
            return false;
        };
        let len = match &self.editor {
            Some(editor) if self.pending.is_none() => editor.read(cx).value().len(),
            _ => self.pending.as_ref().unwrap_or(&file.text).len(),
        };
        is_markdown(&self.path) && len > FORMAT_CAP
    }

    fn open_external(&mut self, cx: &mut Context<Self>) {
        let (path, dirs) = (self.path.clone(), self.dirs.clone());
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { open_externally(&path, &dirs) })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.error = result
                    .err()
                    .map(|e| format!("Could not open the file: {e}"));
                cx.notify();
            });
        })
        .detach();
    }

    /// Makes the editor for this window (again after the tab moved to another one) and hands
    /// it the pending text.
    ///
    /// At `let focused = window.focused(cx);`: Moving the cursor focuses the editor; a reload must
    /// not take the focus.
    fn sync_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.state, State::Text(_)) {
            return;
        }
        let here = window.window_handle().window_id();
        if self.editor.is_some() && self.editor_window != Some(here) {
            if self.pending.is_none() {
                self.pending = self.text(cx);
            }
            self.editor = None;
        }
        if self.editor.is_none() {
            let language = language(&self.path);
            let editor = cx.new(|cx| {
                EditorState::new(window, cx)
                    .language(language)
                    .line_number(true)
                    .soft_wrap(false)
                    .searchable(true)
            });
            self.editor_sub = Some(cx.subscribe(&editor, |v, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    v.refresh_dirty(cx);
                }
            }));
            self.editor = Some(editor);
            self.editor_window = Some(here);
            if self.pending.is_none()
                && let State::Text(file) = &self.state
            {
                self.pending = Some(file.text.clone());
            }
        }
        if let (Some(editor), Some(value)) = (self.editor.clone(), self.pending.take()) {
            let last = value.matches('\n').count();
            editor.update(cx, |s, cx| s.set_value(value, window, cx));
            if let Some((mut position, scroll)) = self.keep.take()
                && self.goto.is_none()
            {
                position.line = position.line.min(u32::try_from(last).unwrap_or(u32::MAX));
                let focused = window.focused(cx);
                editor.update(cx, |s, cx| {
                    s.set_cursor_position(position, window, cx);
                    s.set_scroll_offset(scroll, cx);
                });
                match focused {
                    Some(focused) => window.focus(&focused, cx),
                    None => window.blur(cx),
                }
            }
            self.refresh_dirty(cx);
        }
        if let Some(editor) = self.editor.clone()
            && let Some(position) = self.goto.take()
        {
            editor.update(cx, |s, cx| s.set_cursor_position(position, window, cx));
        }
    }

    /// Opens the file a link in formatted markdown names, when it exists.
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
                this.update(cx, |_, cx| cx.emit(FileEvent::Open(target)));
            }
        })
    }

    fn render_prompt(&self, prompt: Prompt, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let button = |id: &'static str, label: &'static str| {
            Button::new(id).small().h(HIT_TARGET).label(label)
        };
        let (message, buttons) = match prompt {
            Prompt::Close => (
                "Save the changes before closing?",
                vec![
                    button("file-close-save", "Save")
                        .primary()
                        .on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.save_and_close(cx))),
                    button("file-close-cancel", "Cancel")
                        .ghost()
                        .on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.dismiss(cx))),
                    button("file-close-discard", "Discard")
                        .ghost()
                        .ml(space::DESTRUCTIVE)
                        .on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.discard_and_close(cx))),
                ],
            ),
            Prompt::Changed => (
                "This file changed on disk since it was opened.",
                vec![
                    button("file-keep", "Keep editing")
                        .primary()
                        .on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.dismiss(cx))),
                    button("file-reload", "Reload (lose my edits)")
                        .ghost()
                        .on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.reload(cx))),
                    button("file-overwrite", "Overwrite the file")
                        .ghost()
                        .ml(space::DESTRUCTIVE)
                        .on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.save(true, cx))),
                ],
            ),
            Prompt::Missing => (
                "This file was deleted on disk.",
                vec![
                    button("file-recreate", "Write it again")
                        .primary()
                        .on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.save(true, cx))),
                    button("file-keep", "Keep editing")
                        .ghost()
                        .on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.dismiss(cx))),
                ],
            ),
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
            .child(div().mr(space::SM).text_size(text::SMALL).child(message))
            .children(buttons)
            .into_any_element()
    }

    fn render_picture(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let note = |message: String| {
            div()
                .p(space::MD)
                .text_color(muted)
                .child(message)
                .into_any_element()
        };
        let picture = match &self.picture {
            None => return note("Opening\u{2026}".into()),
            Some(Err(why)) => return note(why.clone()),
            Some(Ok(p)) => p,
        };
        let body = div()
            .id("file-picture")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .cursor_pointer()
            .on_click(cx.listener(|v, _: &ClickEvent, _, cx| {
                v.full = !v.full;
                cx.notify();
            }));
        if self.full {
            body.child(
                div()
                    .flex_none()
                    .w(px(picture.width as f32))
                    .h(px(picture.height as f32))
                    .child(image_view::surface(picture)),
            )
            .overflow_scroll()
            .into_any_element()
        } else {
            body.p(space::MD)
                .child(image_view::surface(picture))
                .into_any_element()
        }
    }

    /// At `.child`: Cut off before the `x` in a narrow pane.
    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let editable = matches!(self.state, State::Text(_));
        let marker = if self.dirty { "\u{25cf} " } else { "" };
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
                "file-saved",
                self.pulses.count("saved"),
                theme.success,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(text::CAPTION)
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.muted_foreground)
                    .child(format!("{marker}{}", self.path.display())),
            )
            .children(match &self.picture {
                Some(Ok(p)) => Some(
                    div()
                        .flex_none()
                        .text_size(text::CAPTION)
                        .text_color(theme.muted_foreground)
                        .child(p.summary()),
                ),
                _ => None,
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .overflow_hidden()
                    .gap(space::SM)
                    .when(editable && self.has_preview(), |d| {
                        let large = self.too_large_to_format(cx);
                        let choice = |id: &'static str, label: &'static str, formatted: bool| {
                            Button::new(id)
                                .small()
                                .h(HIT_TARGET)
                                .ghost()
                                .label(label)
                                .selected(self.formatted == formatted)
                                .disabled(formatted && large)
                                .tooltip(if formatted && large {
                                    "Too large to show formatted"
                                } else if cfg!(target_os = "macos") {
                                    "Cmd+Shift+M switches"
                                } else {
                                    "Ctrl+Shift+M switches"
                                })
                                .on_click(cx.listener(move |v, _: &ClickEvent, _, cx| {
                                    v.set_formatted(formatted, cx)
                                }))
                        };
                        let shown = if image_view::is_svg(&self.path) {
                            "Picture"
                        } else {
                            "Formatted"
                        };
                        d.child(
                            div()
                                .flex()
                                .child(choice("file-formatted", shown, true))
                                .child(choice("file-raw", "Raw", false)),
                        )
                    })
                    .when(editable, |d| {
                        d.child(
                            Button::new("file-save")
                                .small()
                                .h(HIT_TARGET)
                                .label("Save")
                                .disabled(!self.dirty || self.saving)
                                .on_click(
                                    cx.listener(|v, _: &ClickEvent, _, cx| v.save(false, cx)),
                                ),
                        )
                    })
                    .child(
                        Button::new("file-external")
                            .small()
                            .h(HIT_TARGET)
                            .ghost()
                            .label("Open in external editor")
                            .on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.open_external(cx))),
                    ),
            )
            .child(
                Button::new("file-close")
                    .small()
                    .w(HIT_TARGET)
                    .h(HIT_TARGET)
                    .flex_none()
                    .ghost()
                    .icon(IconName::Close)
                    .tooltip("Close")
                    .accessibility_label("Close")
                    .on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.close(cx))),
            )
            .into_any_element()
    }
}

/// What the end-to-end tests look at.
#[cfg(test)]
impl FileView {
    pub fn formatted(&self) -> bool {
        self.formatted
    }

    pub fn doc(&self) -> Option<&Doc> {
        self.doc.as_ref()
    }

    pub fn picture(&self) -> Option<&Result<Picture, String>> {
        self.picture.as_ref()
    }

    pub fn doc_top(&self) -> Pixels {
        self.doc_top.get()
    }

    pub fn editor(&self) -> Option<Entity<EditorState>> {
        self.editor.clone()
    }
}

/// A changed file is read once its time and size held still for one poll, so that one written
/// in pieces is not shown half done. `read` is the stamp of what is shown.
fn settled(waiting: &mut Option<Option<Stamp>>, read: Option<Stamp>, now: Option<Stamp>) -> bool {
    if now == read {
        *waiting = None;
        return false;
    }
    waiting.replace(now) == Some(now)
}

/// Runs the Settings editor command, else the system's default application.
///
/// At `cmd.creation_flags(0x0800_0000);`: CREATE_NO_WINDOW
fn open_externally(path: &Path, dirs: &Dirs) -> Result<(), String> {
    let settings = Settings::load_from(dirs).map_err(|e| e.to_string())?;
    let Some((program, args)) = textfile::editor_command(&settings.editor_command, path) else {
        return crate::sidebar::open_in_default_app(path);
    };
    let mut cmd = std::process::Command::new(resolve_program(&program));
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().map_err(|e| format!("{program}: {e}"))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Windows only finds `.exe` by itself; editors are often a `.cmd` (`code`).
fn resolve_program(program: &str) -> PathBuf {
    if !cfg!(windows) || Path::new(program).components().count() > 1 {
        return PathBuf::from(program);
    }
    let dirs = std::env::var_os("PATH").unwrap_or_default();
    find_in(program, std::env::split_paths(&dirs)).unwrap_or_else(|| PathBuf::from(program))
}

fn find_in(program: &str, dirs: impl Iterator<Item = PathBuf>) -> Option<PathBuf> {
    let has_extension = Path::new(program).extension().is_some();
    dirs.flat_map(|dir| {
        let names: Vec<PathBuf> = if has_extension {
            vec![dir.join(program)]
        } else {
            ["exe", "cmd", "bat"]
                .iter()
                .map(|e| dir.join(format!("{program}.{e}")))
                .collect()
        };
        names
    })
    .find(|p| p.is_file())
}

impl Focusable for FileView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for FileView {
    /// At `cx.propagate();`: Without a preview the key is the pane's: it maximises.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_editor(window, cx);
        if self.focus_pending && !matches!(self.state, State::Loading) {
            self.focus_pending = false;
            match (&self.editor, &self.doc) {
                (Some(editor), None) if !(self.formatted && image_view::is_svg(&self.path)) => {
                    editor.update(cx, |s, cx| s.focus(window, cx))
                }
                _ => window.focus(&self.focus, cx),
            }
        }
        let theme = cx.theme().clone();
        let note = |message: &str| {
            div()
                .p(space::MD)
                .text_color(theme.muted_foreground)
                .child(message.to_owned())
                .into_any_element()
        };
        let body = match (&self.state, &self.doc, &self.editor) {
            (State::Loading, ..) => note("Opening\u{2026}"),
            (State::Unreadable(why), ..) => note(why),
            (State::Image, ..) => self.render_picture(cx),
            (State::Text(_), ..) if self.formatted && image_view::is_svg(&self.path) => {
                self.render_picture(cx)
            }
            (State::Text(_), Some(doc), _) => {
                let id = format!("file-preview-{}", self.path.display());
                let mut r = DocRender {
                    theme: &theme,
                    id: &id,
                    link_clicked: Rc::new(Cell::new(false)),
                    checks: None,
                    on_action: None,
                    on_link: Some(self.link_handler(cx)),
                    on_diagram: Some(self.diagram_handler(cx)),
                    editing: None,
                    dir: self.path.parent(),
                    selectable: false,
                };
                let body = div()
                    .id("file-preview-body")
                    .flex_1()
                    .min_h_0()
                    .p(space::MD);
                #[cfg(test)]
                let body = body.child({
                    let top = self.doc_top.clone();
                    gpui::canvas(move |bounds, _, _| top.set(bounds.top()), |_, _, _, _| {})
                });
                body.child(render_doc(doc, &mut r))
                    .overflow_y_scrollbar()
                    .scroll_bounce(true)
                    .into_any_element()
            }
            (State::Text(_), None, Some(editor)) => div()
                .flex_1()
                .min_h_0()
                .child(Editor::new(editor).bordered(false).h(relative(1.0)))
                .into_any_element(),
            (State::Text(_), None, None) => note("Opening\u{2026}"),
        };
        let prompt = self.prompt.map(|p| {
            let banner = self.render_prompt(p, cx);
            wipe_in("file-prompt", banner).into_any_element()
        });
        div()
            .id(SharedString::from(format!(
                "fileview-{}",
                self.path.display()
            )))
            .key_context("FileView")
            .track_focus(&self.focus)
            .on_action(cx.listener(|v, _: &SaveFile, _, cx| v.save(false, cx)))
            .on_action(cx.listener(|v, _: &ToggleFormatted, _, cx| {
                if v.has_preview() {
                    v.set_formatted(!v.formatted, cx);
                } else {
                    cx.propagate();
                }
            }))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(self.render_header(cx))
            .children(prompt)
            .children(self.error.clone().map(|e| {
                div()
                    .px(space::SM)
                    .py(space::XS)
                    .text_xs()
                    .text_color(theme.danger)
                    .child(e)
            }))
            .child(body)
            .child(paint_probe("file"))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn language_is_the_extension_or_the_name() {
        assert_eq!(language(Path::new("a/b.RS")), "rs");
        assert_eq!(language(Path::new("a/Makefile")), "makefile");
        assert!(is_markdown(Path::new("x.MD")) && !is_markdown(Path::new("x.rs")));
    }

    /// At `assert!(!settled(&mut waiting, second, None));`: Deleting it waits the same.
    #[test]
    fn a_change_is_read_once_the_file_holds_still() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.md");
        let write = |text: &str| {
            std::fs::write(&path, text).unwrap();
            stamp_of(&path)
        };
        let read = write("a");
        let mut waiting = None;
        assert!(!settled(&mut waiting, read, read));
        let first = write("ab");
        assert!(!settled(&mut waiting, read, first));
        let second = write("abc");
        assert!(!settled(&mut waiting, read, second));
        assert!(settled(&mut waiting, read, second));
        assert!(!settled(&mut waiting, second, None));
        assert!(settled(&mut waiting, second, None));
    }

    #[test]
    fn a_program_is_found_with_a_windows_extension() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("ed.cmd"), "").unwrap();
        let found = |name: &str| find_in(name, std::iter::once(dir.path().to_path_buf()));
        assert_eq!(found("ed"), Some(dir.path().join("ed.cmd")));
        assert_eq!(found("ed.cmd"), Some(dir.path().join("ed.cmd")));
        assert_eq!(found("other"), None);
    }
}
