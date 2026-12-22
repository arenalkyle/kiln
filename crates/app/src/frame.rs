//! Title bar for Linux compositors that draw no window decorations (WSLg, GNOME Wayland).
//! Without it the window cannot be moved, minimised or closed.

use std::rc::Rc;

use gpui::{AnyView, App, Context, Decorations, Render, SharedString, Window, div, prelude::*};
use gpui_component::TitleBar;

type Close = dyn Fn(&mut Window, &mut App);

pub struct Frame {
    view: AnyView,
    title: SharedString,
    close: Rc<Close>,
}

impl Frame {
    /// `close` runs for the title bar's close button, which skips `on_window_should_close`.
    pub fn new(
        view: impl Into<AnyView>,
        title: impl Into<SharedString>,
        close: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            view: view.into(),
            title: title.into(),
            close: Rc::new(close),
        }
    }
}

impl Render for Frame {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let draw = cfg!(target_os = "linux")
            && matches!(window.window_decorations(), Decorations::Client { .. });
        let close = self.close.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .when(draw, |this| {
                this.child(
                    TitleBar::new()
                        .on_close_window(move |_, window, cx| close(window, cx))
                        .child(self.title.clone()),
                )
            })
            .child(div().flex_1().min_h_0().child(self.view.clone()))
    }
}
