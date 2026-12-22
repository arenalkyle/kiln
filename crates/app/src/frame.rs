//! The title bar of a detached window, drawn by Kiln. (The main window's is part of
//! [`crate::app::AppView`].) Linux compositors that draw decorations themselves keep theirs.

use std::rc::Rc;

use gpui::{
    AnyView, App, Context, Decorations, FontWeight, Render, SharedString, Window, div, prelude::*,
};
use gpui_component::{ActiveTheme, TitleBar};

use crate::tokens::text;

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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let draw = !cfg!(target_os = "linux")
            || matches!(window.window_decorations(), Decorations::Client { .. });
        let close = self.close.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .when(draw, |this| {
                this.child(
                    TitleBar::new()
                        .bg(cx.theme().title_bar)
                        .on_close_window(move |_, window, cx| close(window, cx))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .text_size(text::SMALL)
                                .font_weight(FontWeight::BOLD)
                                .child(self.title.clone()),
                        ),
                )
            })
            .child(div().flex_1().min_h_0().child(self.view.clone()))
    }
}
