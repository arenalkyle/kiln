//! A File tab: one text file in a code editor, saved with Ctrl/Cmd+S, with a markdown preview
//! and "Open in external editor". Loading and saving (`kiln_core::textfile`) run off the UI
//! thread; a file that changed on disk is never overwritten without asking.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, KeyBinding, Render, SharedString, Subscription, Window, WindowId, actions, div,
    prelude::*, relative,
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

use crate::markdown::{DocRender, OnLink, render_doc};
use crate::motion::{pulse, wipe_in};
use crate::terminal_view::OpenPath;
use crate::tokens::{HIT_TARGET, space, text};
use crate::ui::{Pulses, paint_probe};

actions!(kiln_file, [SaveFile]);

const POLL: Duration = Duration::from_millis(500);

pub fn bind_keys(cx: &mut App) {
    let key = if cfg!(target_os = "macos") {
        "cmd-s"
    } else {
        "ctrl-s"
    };
    cx.bind_keys([KeyBinding::new(key, SaveFile, Some("FileView"))]);
}

/// What the tab tells the terminal area.
pub enum FileEvent {
    /// The unsaved marker appeared or went.
    DirtyChanged(bool),
    /// Close the tab now: the edits are saved or were discarded.
    Close,
    /// A file link in the preview.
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
    /// The markdown preview, when it is shown.
    preview: Option<Doc>,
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
            preview: None,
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
        this
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// The editor's text while it has unsaved changes.
    pub fn unsaved_text(&self, cx: &App) -> Option<String> {
        if !self.dirty {
            return None;
        }
        // `pending` holds the text while the editor moves to another window.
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
    pub fn goto(&mut self, line: u32, column: u32, cx: &mut Context<Self>) {
        self.goto = Some(Position::new(
            line.saturating_sub(1),
            column.saturating_sub(1),
        ));
        // Lines are those of the source, not of a markdown preview.
        self.preview = None;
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
    }

    /// Reads the file again, discarding edits.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let path = self.path.clone();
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

    fn apply(&mut self, loaded: kiln_core::Result<Loaded>, cx: &mut Context<Self>) {
        self.prompt = None;
        self.error = None;
        self.preview = None;
        match loaded {
            Ok(Loaded::Text(file)) => {
                self.pending = Some(file.text.clone());
                self.state = State::Text(file);
            }
            Ok(other) => {
                self.editor = None;
                self.state = State::Unreadable(unreadable(&other).unwrap_or_default());
            }
            Err(e) => {
                self.editor = None;
                self.state = State::Unreadable(e.to_string());
            }
        }
        self.set_dirty(false, cx);
        cx.notify();
    }

    fn start_polling(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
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
                if now == stamp {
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
    fn disk_changed(
        &mut self,
        stamp: Option<Stamp>,
        loaded: kiln_core::Result<Loaded>,
        cx: &mut Context<Self>,
    ) {
        if self.saving {
            return;
        }
        self.stamp = stamp;
        let State::Text(file) = &self.state else {
            self.apply(loaded, cx);
            return;
        };
        match &loaded {
            Ok(Loaded::Text(new)) if new.disk == file.disk => {}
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
                        // The user may have typed while the file was written.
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

    pub fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        self.preview = match self.preview {
            Some(_) => None,
            None => self.text(cx).map(|t| Doc::parse(&t)),
        };
        self.focus_pending = true;
        cx.notify();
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
            editor.update(cx, |s, cx| s.set_value(value, window, cx));
            self.refresh_dirty(cx);
        }
        if let Some(editor) = self.editor.clone()
            && let Some(position) = self.goto.take()
        {
            editor.update(cx, |s, cx| s.set_cursor_position(position, window, cx));
        }
    }

    /// Opens the file a preview link names, when it exists.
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
            // Cut off before the `x` in a narrow pane.
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .overflow_hidden()
                    .gap(space::SM)
                    .when(editable && is_markdown(&self.path), |d| {
                        d.child(
                            Button::new("file-preview")
                                .small()
                                .h(HIT_TARGET)
                                .ghost()
                                .label("Preview")
                                .selected(self.preview.is_some())
                                .on_click(
                                    cx.listener(|v, _: &ClickEvent, _, cx| v.toggle_preview(cx)),
                                ),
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

/// Runs the Settings editor command, else the system's default application.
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
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_editor(window, cx);
        if self.focus_pending && !matches!(self.state, State::Loading) {
            self.focus_pending = false;
            match (&self.editor, &self.preview) {
                (Some(editor), None) => editor.update(cx, |s, cx| s.focus(window, cx)),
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
        let body = match (&self.state, &self.preview, &self.editor) {
            (State::Loading, ..) => note("Opening\u{2026}"),
            (State::Unreadable(why), ..) => note(why),
            (State::Text(_), Some(doc), _) => {
                let id = format!("file-preview-{}", self.path.display());
                let mut r = DocRender {
                    theme: &theme,
                    id: &id,
                    link_clicked: Rc::new(Cell::new(false)),
                    on_action: None,
                    on_link: Some(self.link_handler(cx)),
                    editing: None,
                };
                div()
                    .id("file-preview-body")
                    .flex_1()
                    .min_h_0()
                    .p(space::MD)
                    .child(render_doc(doc, &mut r))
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
