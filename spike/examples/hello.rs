//! Minimal GPUI window: renders text, prints "HELLO PAINTED" on first paint, exits.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use gpui::{
    div, prelude::*, px, rgb, size, App, Bounds, Context, Window, WindowBounds, WindowOptions,
};
use gpui_platform::application;

static PAINTS: AtomicUsize = AtomicUsize::new(0);

struct Hello;

impl Render for Hello {
    fn render(&mut self, w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        if std::env::var_os("HELLO_ANIM").is_some() {
            w.request_animation_frame();
        }
        div()
            .size_full()
            .bg(rgb(0x202030))
            .text_color(rgb(0xffffff))
            .text_xl()
            .child("hello gpui")
            .child(
                gpui::canvas(
                    |_, _, _| (),
                    |_, _, _, _| {
                        if PAINTS.fetch_add(1, Ordering::SeqCst) == 0 {
                            println!("HELLO PAINTED");
                        }
                    },
                )
                .size_full(),
            )
    }
}

fn main() {
    env_logger::init();
    application().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(400.0), px(300.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_, cx| cx.new(|_| Hello),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
        cx.spawn(async move |cx| {
            for _ in 0..200 {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let need = if std::env::var_os("HELLO_ANIM").is_some() {
                    30
                } else {
                    1
                };
                let n = PAINTS.load(Ordering::SeqCst);
                if n >= need {
                    println!("HELLO DONE paints={n}");
                    cx.update(|cx| cx.quit());
                    return;
                }
            }
            eprintln!("HELLO FAIL: paints={}", PAINTS.load(Ordering::SeqCst));
            std::process::exit(1);
        })
        .detach();
    });
}
