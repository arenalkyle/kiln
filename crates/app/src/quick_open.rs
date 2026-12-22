//! Quick-open (Ctrl+P, Cmd+P on macOS): a fuzzy filter over the files of the focused
//! terminal's folder. Typing filters, up and down choose, Enter opens a File tab, Esc closes.

use std::path::PathBuf;

use gpui::{
    App, ClickEvent, Context, Entity, EventEmitter, KeyBinding, Subscription, Window, actions, div,
    prelude::*, px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{Escape, Input, InputEvent, InputState, MoveDown, MoveUp};
use kiln_core::quickopen::{self, Listing};
use kiln_core::terminal::TerminalHandle;

use crate::motion::wipe_in;
use crate::terminal_view::OpenPath;
use crate::tokens::{HIT_TARGET, radius, space, text};

actions!(kiln_quick_open, [QuickOpen, QuickOpenAnywhere]);

/// Rows drawn at once; the list scrolls with the selection.
const ROWS: usize = 12;
const MATCHES: usize = 100;

/// `QuickOpen` leaves the key to full-screen programs; `QuickOpenAnywhere` does not.
pub fn bind_keys(cx: &mut App) {
    let area = Some("TerminalArea");
    if cfg!(target_os = "macos") {
        cx.bind_keys([KeyBinding::new("cmd-p", QuickOpenAnywhere, area)]);
    } else {
        cx.bind_keys([
            KeyBinding::new("ctrl-p", QuickOpen, area),
            KeyBinding::new("ctrl-shift-p", QuickOpenAnywhere, area),
        ]);
    }
}

pub enum QuickOpenEvent {
    /// A file was picked.
    Open(OpenPath),
    /// Closed without a pick; `true` when focus should go back where it was.
    Dismiss(bool),
}

pub struct QuickOpenPanel {
    /// The terminal that was in front when the panel opened, to pass a second Ctrl+P on to.
    pub terminal: Option<TerminalHandle>,
    input: Entity<InputState>,
    /// `None` while the folder is being read.
    listing: Option<Listing>,
    matches: Vec<usize>,
    selected: usize,
    focus_pending: bool,
    _sub: Subscription,
}

impl EventEmitter<QuickOpenEvent> for QuickOpenPanel {}

impl QuickOpenPanel {
    /// Lists the folder `terminal` is in now, else `fallback`.
    pub fn new(
        terminal: Option<TerminalHandle>,
        fallback: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Open a file"));
        let sub = cx.subscribe(&input, |this, _, ev: &InputEvent, cx| match ev {
            InputEvent::Change => this.refilter(cx),
            InputEvent::PressEnter { .. } => this.accept(this.selected, cx),
            _ => {}
        });
        let handle = terminal.clone();
        cx.spawn(async move |this, cx| {
            let listing = cx
                .background_executor()
                .spawn(async move {
                    let folder = handle.and_then(|t| t.current_folder()).unwrap_or(fallback);
                    quickopen::list(&folder)
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.listing = Some(listing);
                v.refilter(cx);
            });
        })
        .detach();
        Self {
            terminal,
            input,
            listing: None,
            matches: Vec::new(),
            selected: 0,
            focus_pending: true,
            _sub: sub,
        }
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        let query = self.input.read(cx).value().to_string();
        if let Some(l) = &self.listing {
            self.matches = quickopen::filter(&l.files, &query, MATCHES);
        }
        self.selected = 0;
        cx.notify();
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let n = self.matches.len();
        if n > 0 {
            self.selected = (self.selected as isize + by).rem_euclid(n as isize) as usize;
            cx.notify();
        }
    }

    fn accept(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some((l, &ix)) = self.listing.as_ref().zip(self.matches.get(row)) else {
            return;
        };
        cx.emit(QuickOpenEvent::Open(OpenPath {
            path: l.root.join(&l.files[ix]),
            line: None,
            column: None,
        }));
    }
}

impl Render for QuickOpenPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.focus_pending) {
            self.input.update(cx, |s, cx| s.focus(window, cx));
        }
        let theme = cx.theme().clone();
        let note = match &self.listing {
            None => "Listing files\u{2026}".to_owned(),
            Some(l) => {
                let more = if l.truncated {
                    " (not all of them)"
                } else {
                    ""
                };
                let none = if self.matches.is_empty() {
                    "No match in "
                } else {
                    ""
                };
                format!("{none}{}{more}", l.root.display())
            }
        };
        let first = self.selected.saturating_sub(ROWS - 1);
        let rows = self
            .matches
            .iter()
            .enumerate()
            .skip(first)
            .take(ROWS)
            .filter_map(|(row, &ix)| {
                let file = self.listing.as_ref()?.files.get(ix)?.clone();
                Some(
                    div()
                        .id(("quick-open-row", row))
                        .min_h(HIT_TARGET)
                        .px(space::SM)
                        .py(space::XS)
                        .rounded(radius::SM)
                        .cursor_pointer()
                        .truncate()
                        .when(row == self.selected, |d| d.bg(theme.secondary))
                        .hover(|d| d.bg(theme.secondary))
                        .on_click(cx.listener(move |v, _: &ClickEvent, _, cx| v.accept(row, cx)))
                        .child(file),
                )
            });
        let card = div()
            .id("quick-open")
            .occlude()
            .w(px(560.0))
            .max_w_full()
            .p(space::XS)
            .flex()
            .flex_col()
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .text_size(text::SMALL)
            .border_1()
            .border_color(theme.border)
            .rounded(radius::SM)
            .shadow_lg()
            .capture_action(cx.listener(|v, _: &MoveUp, _, cx| {
                cx.stop_propagation();
                v.step(-1, cx);
            }))
            .capture_action(cx.listener(|v, _: &MoveDown, _, cx| {
                cx.stop_propagation();
                v.step(1, cx);
            }))
            .capture_action(cx.listener(|_, _: &Escape, _, cx| {
                cx.stop_propagation();
                cx.emit(QuickOpenEvent::Dismiss(true));
            }))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| {
                cx.emit(QuickOpenEvent::Dismiss(false));
            }))
            .child(Input::new(&self.input))
            .children(rows)
            .child(
                div()
                    .px(space::SM)
                    .py(space::XS)
                    .truncate()
                    .text_color(theme.muted_foreground)
                    .child(note),
            );
        wipe_in("quick-open-in", card)
    }
}
