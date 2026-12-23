//! `kiln-desktop`: Kiln GPUI app. First-run and Settings screens (2.2), terminal panes and tabs
//! (4.1); `--smoke` drives them against scratch dirs and exits 0 (see `smoke`).

mod activity_feed;
mod app;
mod assets;
mod awake;
mod brief_panel;
mod browser_panel;
mod cards_model;
mod cards_panel;
mod checks_panel;
mod chips;
mod close_prompt;
#[cfg_attr(not(windows), allow(dead_code))]
mod console;
mod diff_poll;
mod diff_sidebar;
mod diff_view;
mod doc_view;
#[cfg(test)]
mod e2e;
mod file_view;
mod first_run;
mod frame;
mod idle_alert;
mod image_view;
mod live_card;
mod markdown;
mod motion;
mod notifications;
mod notifier;
mod quick_open;
mod restore_bar;
mod search_panel;
mod session_bar;
mod settings_view;
mod sidebar;
mod smoke;
mod sound;
mod status_bar_model;
mod terminal_area;
mod terminal_header;
mod terminal_view;
mod terminal_window;
mod ticker;
mod ticker_model;
mod tickets_model;
mod todo_panel;
mod tokens;
mod toolbar;
mod ui;
mod usage_line;
mod usage_panel;
mod waiting;
mod warnings_model;
mod webview;
mod window_state;
mod writes;

use gpui::{App, AppContext, KeyBinding, WindowBounds, WindowOptions};
use gpui_component::{Root, Theme, TitleBar};
use gpui_platform::application;
use kiln_core::Dirs;
use kiln_core::instance::{self, Claim};

use crate::app::{AppView, OpenSettings};

#[cfg(target_os = "macos")]
const SETTINGS_KEY: &str = "cmd-,";
#[cfg(not(target_os = "macos"))]
const SETTINGS_KEY: &str = "ctrl-,";

/// App-wide setup shared by `main` and the headless tests (`e2e`).
fn init_app(cx: &mut App) {
    gpui_component::init(cx);
    tokens::init(cx);
    cx.bind_keys([KeyBinding::new(SETTINGS_KEY, OpenSettings, None)]);
    terminal_area::bind_keys(cx);
    sidebar::bind_keys(cx);
    cards_panel::bind_keys(cx);
    todo_panel::bind_keys(cx);
    quick_open::bind_keys(cx);
    search_panel::bind_keys(cx);
}

/// A desktop launch has a bare `PATH`; take the login shell's, so `claude` is found. A start
/// from a terminal already has the user's, and there an interactive shell in the background would
/// be stopped by job control until the time limit.
#[cfg(unix)]
#[allow(unsafe_code)]
fn adopt_shell_path() {
    use std::time::Duration;
    // Opens only for a process with a controlling terminal.
    if std::fs::File::open("/dev/tty").is_ok() {
        return;
    }
    let Some(shell) = std::env::var_os("SHELL").filter(|s| !s.is_empty()) else {
        return;
    };
    let current = std::env::var_os("PATH").unwrap_or_default();
    let path = kiln_core::shell_path::login_shell_path(&shell, Duration::from_secs(3))
        .and_then(|p| kiln_core::shell_path::merge(&p, &current));
    if let Some(path) = path {
        // SAFETY: still single-threaded in `main`: nothing else reads the environment, and the
        // probe's reader thread touches none of it.
        unsafe { std::env::set_var("PATH", path) };
    }
}

fn main() {
    // The HTML helper: a webview window in its own process, never reaching GPUI (ADR-0003).
    let args: Vec<String> = std::env::args().collect();
    // The runner of a review's background terminal, and the fake reviewer for smoke runs.
    match args.get(1).map(String::as_str) {
        Some(kiln_core::review::exec::EXEC_FLAG) => {
            std::process::exit(kiln_core::review::exec::exec_main());
        }
        Some("--smoke-reviewer") => std::process::exit(kiln_core::review::fake::run(&args[2..])),
        _ => {}
    }
    if let Some((path, exit_on_load)) = webview::helper_args(&args) {
        webview::run_window(std::path::Path::new(&path), exit_on_load);
    }
    if std::env::args().any(|a| a == "--smoke-stream") {
        smoke::stream_child();
    }
    if std::env::args().any(|a| a == "--smoke-agent") {
        smoke::agent_child();
    }
    #[cfg(windows)]
    console::leave_own_console(&args);
    let scenario = smoke::requested_scenario(&args);
    if scenario.is_none() && args.iter().any(|a| a == "--smoke") {
        smoke::run_all();
    }
    let smoke_env = scenario.map(|s| (s, smoke::SmokeEnv::new(s)));
    let dirs = match &smoke_env {
        Some((_, env)) => env.dirs.clone(),
        None => Dirs::resolve().unwrap_or_else(|e| {
            eprintln!("kiln: {e}");
            std::process::exit(1);
        }),
    };
    if scenario.is_some() {
        std::thread::spawn(|| {
            std::thread::sleep(smoke::SCENARIO_TIMEOUT);
            smoke::fail("overall timeout");
        });
    }
    // One Kiln per data folder (ADR-0016). Helpers have left above; smoke runs take no part.
    let primary = match scenario {
        None => match instance::claim(&dirs, instance::ANSWER_TIMEOUT, |_first| {
            // Without this Windows only flashes the first one's taskbar button.
            #[cfg(windows)]
            console::allow_foreground(_first);
        }) {
            Claim::Primary(primary) => Some(primary),
            Claim::Shown => return,
            Claim::Unavailable(why) => {
                eprintln!("kiln: {why}");
                None
            }
        },
        Some(_) => None,
    };
    #[cfg(unix)]
    if scenario.is_none() {
        adopt_shell_path();
    }
    // Also after `adopt_shell_path`, for the thread.
    let pasted = dirs.pasted_dir();
    std::thread::spawn(move || {
        kiln_core::pasted::clean_up(&pasted, std::time::SystemTime::now());
    });
    // After `adopt_shell_path`: its `set_var` needs a process without other threads.
    // Each request carries the sender that confirms it.
    let (show, shows) = flume::unbounded::<flume::Sender<()>>();
    let _held = primary.and_then(|primary| {
        primary
            .serve(move || {
                let (shown, done) = flume::bounded(1);
                show.send(shown).is_ok() && done.recv_timeout(instance::ANSWER_TIMEOUT).is_ok()
            })
            .map_err(|e| eprintln!("kiln: instance channel: {e}"))
            .ok()
    });
    let app = application().with_assets(assets::Assets);
    app.run(move |cx: &mut App| {
        init_app(cx);
        // Smoke runs show none.
        if scenario.is_none() {
            #[cfg(windows)]
            console::adopt_app_id(notifier::WINDOWS_APP_ID);
            cx.set_global(notifier::Desktop(std::sync::Arc::new(notifier::OsNotifier)));
            cx.set_global(sound::Speaker(std::sync::Arc::new(sound::OsPlayer {
                dir: dirs.data_dir().join("sounds"),
            })));
        }
        // A smoke scenario has its own place on screen; the user's window is where it was.
        let (bounds, display_id) = if scenario.is_some() {
            (WindowBounds::Windowed(smoke::window_bounds(&args)), None)
        } else {
            window_state::restore(&dirs, cx)
        };
        let main_window = cx.open_window(
            WindowOptions {
                window_bounds: Some(bounds),
                display_id,
                app_id: Some(ui::APP_ID.to_owned()),
                icon: ui::window_icon(),
                // Kiln draws its own title bar (`AppView`).
                ..TitleBar::window_options()
            },
            move |window, cx| {
                Theme::sync_system_appearance(Some(window), cx);
                let view = cx.new(|cx| AppView::new(dirs, window, cx));
                // Closing the main window quits the app (and so ends every terminal), unless
                // a File tab has unsaved changes.
                let closing = view.clone();
                window.on_window_should_close(cx, move |_, cx| {
                    let quit = closing.update(cx, |v, cx| v.confirm_quit(cx));
                    if quit {
                        cx.quit();
                    }
                    quit
                });
                if let Some((scenario, env)) = smoke_env {
                    let v = view.clone();
                    window
                        .spawn(cx, async move |cx| {
                            smoke::run(cx, v, &env, scenario).await;
                            let _ = cx.update(|_, cx| cx.quit());
                        })
                        .detach();
                }
                cx.new(|cx| Root::new(view, window, cx))
            },
        );
        cx.spawn(async move |cx| {
            let window = match main_window.await {
                Ok(window) => window,
                Err(e) => return eprintln!("kiln: {e:#}"),
            };
            // A second start asks for the window.
            while let Ok(shown) = shows.recv_async().await {
                let front = window.update(cx, |_, window, cx| {
                    window.activate_window();
                    cx.activate(true);
                });
                if front.is_ok() {
                    // The asker may have given up.
                    let _ = shown.send(());
                }
            }
        })
        .detach();
        cx.activate(true);
    });
}
