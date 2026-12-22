//! The narrow far-left Session bar: the Claude and Shell buttons and the numbered Sessions.
//! One number is one terminal; [`Numbers`] hands them out.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, Context, Entity, IntoElement, MouseButton, MouseDownEvent, PathPromptOptions,
    Render, SharedString, Subscription, Window, deferred, div, prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{ActiveTheme, Sizable};
use kiln_core::terminal::TerminalId;
use kiln_core::windows::WindowId;

use crate::motion::{busy_after, pulse, wipe_in};
use crate::terminal_area::TerminalArea;
use crate::terminal_window::DragTab;
use crate::tokens::{HIT_TARGET, radius, space, text};
use crate::ui::{Pulses, hit_box};

const WIDTH: f32 = 72.0;

/// The numbers of the open terminals: 1, 2, 3... in the order they opened, across all windows.
/// A number is not given out twice.
#[derive(Debug, Default)]
pub struct Numbers {
    last: u32,
    by_terminal: BTreeMap<TerminalId, u32>,
}

impl Numbers {
    /// The terminal's number; a new terminal gets the next one.
    pub fn assign(&mut self, terminal: TerminalId) -> u32 {
        *self.by_terminal.entry(terminal).or_insert_with(|| {
            self.last += 1;
            self.last
        })
    }

    pub fn remove(&mut self, terminal: TerminalId) {
        self.by_terminal.remove(&terminal);
    }

    pub fn get(&self, terminal: TerminalId) -> Option<u32> {
        self.by_terminal.get(&terminal).copied()
    }

    /// Open terminals with their numbers, lowest first.
    pub fn list(&self) -> Vec<(u32, TerminalId)> {
        let mut list: Vec<_> = self.by_terminal.iter().map(|(t, n)| (*n, *t)).collect();
        list.sort_unstable();
        list
    }
}

/// What a button of the bar starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Launch {
    /// A shell with the agent command typed into it.
    Claude,
    Shell,
}

impl Launch {
    fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Shell => "Shell",
        }
    }
}

/// Where a new Session starts: the focused terminal's folder while it exists, else the
/// Workspace root.
pub fn start_folder(current: Option<PathBuf>, root: &Path) -> PathBuf {
    current
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| root.to_path_buf())
}

/// A typed folder path, `~/` meaning the home folder.
fn typed_folder(typed: &str) -> PathBuf {
    let typed = typed.trim();
    match (typed.strip_prefix("~/"), std::env::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(typed),
    }
}

/// The popover beside a button.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Popover {
    /// The right-click menu.
    Menu(Launch),
    /// The path is typed: there is no system folder picker.
    Typed(Launch),
}

pub struct SessionBar {
    area: Entity<TerminalArea>,
    window: WindowId,
    popover: Option<Popover>,
    path: Entity<InputState>,
    error: Option<String>,
    pulses: Pulses,
    _subs: Vec<Subscription>,
}

impl SessionBar {
    pub fn new(
        area: Entity<TerminalArea>,
        id: WindowId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let path = cx.new(|cx| InputState::new(window, cx).placeholder("Folder path"));
        let subs = vec![
            cx.observe(&area, |_, _, cx| cx.notify()),
            cx.subscribe_in(&path, window, |this, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.use_typed(cx);
                }
            }),
        ];
        Self {
            area,
            window: id,
            popover: None,
            path,
            error: None,
            pulses: Pulses::default(),
            _subs: subs,
        }
    }

    fn start(&mut self, launch: Launch, folder: Option<PathBuf>, cx: &mut Context<Self>) {
        self.popover = None;
        self.pulses.fire(launch.name());
        let id = self.window;
        self.area
            .update(cx, |a, acx| a.start(id, launch, folder, acx));
        cx.notify();
    }

    fn choose_folder(&mut self, launch: Launch, window: &mut Window, cx: &mut Context<Self>) {
        self.popover = None;
        self.error = None;
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Start here".into()),
        });
        cx.spawn_in(window, async move |this, cx| match rx.await {
            Ok(Ok(Some(paths))) => {
                if let Some(path) = paths.into_iter().next() {
                    let _ = this.update(cx, |this, cx| this.start(launch, Some(path), cx));
                }
            }
            Ok(Err(e)) => {
                let _ = this.update(cx, |this, cx| {
                    this.popover = Some(Popover::Typed(launch));
                    this.error = Some(format!("No folder picker, type the path instead. ({e:#})"));
                    cx.notify();
                });
            }
            Ok(Ok(None)) | Err(_) => {}
        })
        .detach();
        cx.notify();
    }

    fn use_typed(&mut self, cx: &mut Context<Self>) {
        let Some(Popover::Typed(launch)) = self.popover else {
            return;
        };
        let typed = self.path.read(cx).value().to_string();
        let folder = typed_folder(&typed);
        if folder.is_dir() {
            self.error = None;
            self.start(launch, Some(folder), cx);
        } else {
            self.error = Some(format!("\"{}\" is not a folder", typed.trim()));
            cx.notify();
        }
    }

    fn render_button(&self, launch: Launch, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let id = SharedString::from(format!("bar-{}", launch.name()));
        let button = Button::new(id)
            .small()
            .w_full()
            .h(px(32.0))
            .label(launch.name())
            .on_click(cx.listener(move |this, _, _, cx| this.start(launch, None, cx)));
        // One primary action.
        let button = match launch {
            Launch::Claude => button.primary(),
            Launch::Shell => button.outline(),
        };
        let mut slot = div()
            .relative()
            .w_full()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    this.popover = Some(Popover::Menu(launch));
                    this.error = None;
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(button)
            .children(pulse(
                match launch {
                    Launch::Claude => "bar-pulse-claude",
                    Launch::Shell => "bar-pulse-shell",
                },
                self.pulses.count(launch.name()),
                theme.foreground,
            ));
        let content = match self.popover {
            Some(Popover::Menu(l)) if l == launch => Some(
                Button::new("bar-choose-folder")
                    .small()
                    .h(HIT_TARGET)
                    .ghost()
                    .label("Choose folder\u{2026}")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.choose_folder(launch, window, cx);
                    }))
                    .into_any_element(),
            ),
            Some(Popover::Typed(l)) if l == launch => Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(space::XS)
                    .w(px(280.0))
                    .text_size(text::SMALL)
                    .children(self.error.clone())
                    .child(Input::new(&self.path))
                    .child(
                        Button::new("bar-use-path")
                            .small()
                            .h(HIT_TARGET)
                            .label("Use path")
                            .on_click(cx.listener(|this, _, _, cx| this.use_typed(cx))),
                    )
                    .into_any_element(),
            ),
            _ => None,
        };
        if let Some(content) = content {
            let popover = div()
                .id("bar-popover")
                .occlude()
                .p(space::XS)
                .rounded(radius::MD)
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.popover = None;
                    cx.notify();
                }))
                .child(content);
            slot = slot.child(deferred(
                div()
                    .absolute()
                    .top_0()
                    .left(px(WIDTH - 4.0))
                    .child(wipe_in("bar-popover-wipe", popover)),
            ));
        }
        slot.into_any_element()
    }

    fn render_number(
        &self,
        number: u32,
        terminal: TerminalId,
        focused: bool,
        exited: bool,
        label: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let hover = theme.border;
        let key = format!("bar-number-{number}");
        let drag = DragTab::new(terminal, format!("{number}  {label}").into());
        let count = self.pulses.count(&key);
        hit_box()
            .id(SharedString::from(key.clone()))
            .relative()
            .w_full()
            .rounded(radius::MD)
            .border_1()
            .border_color(if focused { theme.primary } else { theme.border })
            .bg(if focused {
                theme.list_active
            } else {
                theme.popover
            })
            .font_family(theme.mono_font_family.clone())
            .when(exited, |d| d.text_color(theme.muted_foreground))
            .text_size(text::BODY)
            .cursor_pointer()
            .hover(move |d| d.bg(hover))
            .tooltip(move |window, cx| {
                gpui_component::tooltip::Tooltip::new(label.clone()).build(window, cx)
            })
            // Draggable like a tab: onto a pane, or out of the window.
            .on_drag(drag, DragTab::ghost)
            // The click must not move the focus to the bar.
            .on_mouse_down(MouseButton::Left, |_: &MouseDownEvent, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            // On release, so that dragging a number does not first move its tab.
            .on_click(cx.listener(move |this, _, _, cx| {
                this.pulses.fire(key.clone());
                let id = this.window;
                this.area
                    .update(cx, |a, acx| a.show_numbered(id, terminal, acx));
            }))
            .child(number.to_string())
            .children(pulse("bar-pulse-number", count, theme.foreground))
            .into_any_element()
    }
}

impl Render for SessionBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let area = self.area.read(cx);
        let focused = area.active_terminal(self.window);
        let starting = area.starting();
        let sessions: Vec<_> = area
            .numbers()
            .list()
            .into_iter()
            .map(|(n, t)| {
                let exited = area.terminal(t).is_some_and(|h| !h.is_alive());
                let label = area.windows().tab(t).map(|tab| area.tab_label(tab));
                (n, t, exited, label.unwrap_or_default())
            })
            .collect();
        let mut list = div()
            .id("bar-sessions")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .gap(space::XS)
            .overflow_y_scroll();
        for (n, t, exited, label) in sessions {
            list = list.child(self.render_number(n, t, focused == Some(t), exited, label, cx));
        }
        if starting > 0 {
            list = list.child(busy_after(
                div()
                    .flex()
                    .flex_none()
                    .justify_center()
                    .h(HIT_TARGET)
                    .child("\u{2026}"),
                "bar-busy",
            ));
        }
        div()
            .flex()
            .flex_none()
            .flex_col()
            .items_center()
            .gap(space::XS)
            .w(px(WIDTH))
            .h_full()
            .p(space::XS)
            .bg(cx.theme().sidebar)
            .border_r_1()
            .border_color(cx.theme().border)
            .child(self.render_button(Launch::Claude, cx))
            .child(self.render_button(Launch::Shell, cx))
            .child(div().flex_none().w_full().h(px(1.0)).bg(cx.theme().border))
            .child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_count_up_and_are_not_reused() {
        let mut n = Numbers::default();
        let (a, b, c) = (TerminalId(7), TerminalId(3), TerminalId(9));
        assert_eq!((n.assign(a), n.assign(b), n.assign(a)), (1, 2, 1));
        n.remove(b);
        assert_eq!(n.get(b), None);
        assert_eq!(n.assign(c), 3);
        assert_eq!(n.list(), [(1, a), (3, c)]);
    }

    #[test]
    fn a_session_starts_in_the_current_folder_else_the_workspace_root() {
        let root = Path::new("root");
        let here = std::env::temp_dir();
        assert_eq!(start_folder(Some(here.clone()), root), here);
        assert_eq!(start_folder(Some(here.join("gone")), root), root);
        assert_eq!(start_folder(None, root), root);
    }
}
