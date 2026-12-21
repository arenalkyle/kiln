//! `kiln-desktop`: Kiln GPUI app. Minimal shell for 2.1; `--smoke` opens a window, waits for
//! the first paint, then exits 0 (non-zero after 20 s).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use gpui::{
    App, Bounds, Context, Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb, size,
};
use gpui_platform::application;
use kiln_core::{Dirs, Settings};

static PAINTS: AtomicUsize = AtomicUsize::new(0);
const SMOKE_TIMEOUT: Duration = Duration::from_secs(20);

struct Shell {
    workspace: String,
}

impl Render for Shell {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .bg(rgb(0x1e1e24))
            .text_color(rgb(0xf0f0f0))
            .child(div().text_xl().child("Kiln"))
            .child(self.workspace.clone())
            .child(
                gpui::canvas(
                    |_, _, _| (),
                    |_, _, _, _| {
                        PAINTS.fetch_add(1, Ordering::SeqCst);
                    },
                )
                .size_full(),
            )
    }
}

fn load_workspace_label(smoke: bool) -> String {
    let dirs = if smoke && std::env::var_os(kiln_core::dirs::ENV_CONFIG_DIR).is_none() {
        let tmp = std::env::temp_dir().join("kiln-smoke");
        Ok(Dirs::new(tmp.join("config"), tmp.join("data")))
    } else {
        Dirs::resolve()
    };
    let settings = dirs
        .and_then(|d| Settings::load_from(&d))
        .unwrap_or_default();
    settings
        .workspace_path
        .map_or_else(|| "No Workspace".to_string(), |p| p.display().to_string())
}

fn main() {
    let smoke = std::env::args().any(|a| a == "--smoke");
    let workspace = load_workspace_label(smoke);
    application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(640.0), px(360.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_, cx| cx.new(|_| Shell { workspace }),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
        if smoke {
            cx.spawn(async move |cx| {
                let step = Duration::from_millis(50);
                let mut waited = Duration::ZERO;
                while waited < SMOKE_TIMEOUT {
                    cx.background_executor().timer(step).await;
                    waited += step;
                    if PAINTS.load(Ordering::SeqCst) > 0 {
                        println!("SMOKE OK");
                        cx.update(|cx| cx.quit());
                        return;
                    }
                }
                eprintln!("SMOKE FAIL: no first paint within {SMOKE_TIMEOUT:?}");
                std::process::exit(1);
            })
            .detach();
        }
    });
}
