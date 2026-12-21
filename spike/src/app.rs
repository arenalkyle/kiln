//! GPUI shell: window roots (tab strip + terminal views) over a shared
//! [`Workspace`] model. Moving a tab creates a new view in the target window
//! onto the same [`TerminalHandle`].

use std::collections::HashMap;

use anyhow::Result;
use gpui::{
    div, prelude::*, px, rgb, size, App, Bounds, Context, Entity, SharedString, Subscription,
    TitlebarOptions, Window, WindowBounds, WindowOptions,
};

use crate::term::{
    default_shell, GridSize, ShellSpec, TerminalHandle, TerminalId, DEFAULT_SCROLLBACK,
};
use crate::view::TerminalView;
use crate::workspace::{WindowId, Workspace, MAIN_WINDOW};

pub struct AppState {
    pub ws: Workspace,
    pub shell: ShellSpec,
}

/// Spawns a new shell terminal as a tab in the main window.
pub fn new_tab(state: &Entity<AppState>, cx: &mut App) -> Result<TerminalId> {
    let shell = state.read(cx).shell.clone();
    let handle = TerminalHandle::spawn(
        &shell,
        GridSize {
            cols: 80,
            lines: 24,
        },
        DEFAULT_SCROLLBACK,
    )?;
    Ok(state.update(cx, |s, cx| {
        let id = s.ws.add_terminal(MAIN_WINDOW, handle);
        cx.notify();
        id
    }))
}

/// Moves the tab into a new window.
pub fn detach(state: &Entity<AppState>, tid: TerminalId, cx: &mut App) -> Option<WindowId> {
    let wid = state.update(cx, |s, cx| {
        let w = s.ws.detach(tid);
        cx.notify();
        w
    })?;
    open_detached_window(state.clone(), wid, cx);
    Some(wid)
}

/// Moves the tab back into the main window.
pub fn redock(state: &Entity<AppState>, tid: TerminalId, cx: &mut App) -> bool {
    state.update(cx, |s, cx| {
        let ok = s.ws.redock(tid);
        cx.notify();
        ok
    })
}

fn title_of(h: &TerminalHandle) -> SharedString {
    h.with_model(|m| m.title())
        .unwrap_or_else(|| format!("Terminal {}", h.id().0))
        .into()
}

pub fn open_main_window(state: Entity<AppState>, cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(1000.0), px(650.0)), cx);
    let opened = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("Kiln spike".into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        move |window, cx| {
            window.on_window_should_close(cx, |_, cx| {
                cx.quit();
                true
            });
            cx.new(|cx| WindowRoot::new(MAIN_WINDOW, state, window, cx))
        },
    );
    opened.detach_and_log_err(cx);
}

fn open_detached_window(state: Entity<AppState>, wid: WindowId, cx: &mut App) {
    cx.defer(move |cx| {
        let bounds = Bounds::centered(None, size(px(800.0), px(500.0)), cx);
        let st = state.clone();
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Kiln spike (detached)".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                // Closing a detached window re-docks its tab instead of losing it.
                let st2 = st.clone();
                window.on_window_should_close(cx, move |_, cx| {
                    let tabs = st2
                        .read(cx)
                        .ws
                        .window(wid)
                        .map(|w| w.tabs.clone())
                        .unwrap_or_default();
                    for t in tabs {
                        redock(&st2, t, cx);
                    }
                    true
                });
                cx.new(|cx| WindowRoot::new(wid, st, window, cx))
            },
        );
        opened.detach_and_log_err(cx);
    });
}

pub struct WindowRoot {
    window_id: WindowId,
    state: Entity<AppState>,
    views: HashMap<TerminalId, Entity<TerminalView>>,
    _sub: Subscription,
}

impl WindowRoot {
    fn new(
        window_id: WindowId,
        state: Entity<AppState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let sub = cx.observe_in(&state, window, move |this, state, window, cx| {
            if window_id != MAIN_WINDOW && state.read(cx).ws.window(window_id).is_none() {
                window.remove_window();
            } else {
                cx.notify();
            }
            let _ = this;
        });
        Self {
            window_id,
            state,
            views: HashMap::new(),
            _sub: sub,
        }
    }

    fn button(label: &'static str, id: impl Into<gpui::ElementId>) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(rgb(0x3a3a3a))
            .hover(|s| s.bg(rgb(0x505050)))
            .cursor_pointer()
            .text_xs()
            .child(label)
    }
}

impl Render for WindowRoot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(tabs) = self.state.read(cx).ws.window(self.window_id).cloned() else {
            return div().size_full().into_any_element();
        };
        let mut handles = Vec::new();
        for t in &tabs.tabs {
            if let Some(h) = self.state.read(cx).ws.terminal(*t).cloned() {
                handles.push(h);
            }
        }
        for h in &handles {
            if !self.views.contains_key(&h.id()) {
                let h = h.clone();
                let view = cx.new(|cx| TerminalView::new(h.clone(), window, cx));
                self.views.insert(h.id(), view);
            }
        }
        self.views.retain(|k, _| tabs.tabs.contains(k));

        let is_main = self.window_id == MAIN_WINDOW;
        let state = self.state.clone();
        let active = tabs.active;
        let mut strip = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .p_1()
            .bg(rgb(0x252526))
            .text_color(rgb(0xcccccc));

        for h in &handles {
            let tid = h.id();
            let selected = active == Some(tid);
            let st_sel = state.clone();
            let wid = self.window_id;
            let tab = div()
                .id(("tab", tid.0))
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .rounded_sm()
                .bg(if selected {
                    rgb(0x1e1e1e)
                } else {
                    rgb(0x2d2d2d)
                })
                .cursor_pointer()
                .text_xs()
                .child(title_of(h))
                .on_click(cx.listener(move |this, _, _, cx| {
                    st_sel.update(cx, |s, cx| {
                        s.ws.select(wid, tid);
                        cx.notify();
                    });
                    if let Some(v) = this.views.get(&tid) {
                        v.update(cx, |v, cx| v.request_focus(cx));
                    }
                }));
            let st = state.clone();
            let action = if is_main {
                Self::button("Detach", ("detach", tid.0)).on_click(cx.listener(
                    move |_, _, _, cx| {
                        let st = st.clone();
                        cx.defer(move |cx| {
                            detach(&st, tid, cx);
                        });
                    },
                ))
            } else {
                Self::button("Re-dock", ("redock", tid.0)).on_click(cx.listener(
                    move |_, _, _, cx| {
                        let st = st.clone();
                        cx.defer(move |cx| {
                            redock(&st, tid, cx);
                        });
                    },
                ))
            };
            strip = strip.child(tab.child(action));
        }
        if is_main {
            let st = state.clone();
            strip = strip.child(Self::button("+", "new-tab").on_click(cx.listener(
                move |_, _, _, cx| {
                    let st = st.clone();
                    cx.defer(move |cx| {
                        if let Err(e) = new_tab(&st, cx) {
                            log::error!("new tab: {e:#}");
                        }
                    });
                },
            )));
        }

        let body = active.and_then(|t| self.views.get(&t).cloned());
        let st_keys = state.clone();
        let wid = self.window_id;
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x1e1e1e))
            .capture_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, _, cx| {
                let k = &ev.keystroke;
                if !(k.modifiers.control && k.modifiers.shift) {
                    return;
                }
                let st = st_keys.clone();
                let active = st.read(cx).ws.window(wid).and_then(|w| w.active);
                match k.key.as_str() {
                    "t" => {
                        cx.defer(move |cx| {
                            let _ = new_tab(&st, cx);
                        });
                    }
                    "d" if wid == MAIN_WINDOW => {
                        if let Some(t) = active {
                            cx.defer(move |cx| {
                                detach(&st, t, cx);
                            });
                        }
                    }
                    "r" if wid != MAIN_WINDOW => {
                        if let Some(t) = active {
                            cx.defer(move |cx| {
                                redock(&st, t, cx);
                            });
                        }
                    }
                    _ => return,
                }
                cx.stop_propagation();
                let _ = this;
            }))
            .child(strip)
            .child(div().flex_1().min_h_0().children(body))
            .into_any_element()
    }
}

/// Builds the initial shared state.
pub fn new_state(cx: &mut App) -> Entity<AppState> {
    cx.new(|_| AppState {
        ws: Workspace::new(),
        shell: default_shell(),
    })
}
