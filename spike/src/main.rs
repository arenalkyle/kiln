use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::{prelude::*, App, AsyncApp};
use gpui_platform::application;
use kiln_spike::app::{self, AppState};
use kiln_spike::browser::{self, find_browser};
use kiln_spike::cards::CARD_RENDERS;
use kiln_spike::screencast::{self, FRAME_PAINTS};
use kiln_spike::term::{GridSize, TerminalHandle};
use kiln_spike::view::PAINTS;
use kiln_spike::webview;
use kiln_spike::workspace::MAIN_WINDOW;

static FAILED: AtomicBool = AtomicBool::new(false);

fn fail(cx: &AsyncApp, msg: &str) {
    eprintln!("SMOKE FAIL: {msg}");
    FAILED.store(true, Ordering::SeqCst);
    cx.update(|cx| cx.quit());
}

async fn wait_until(cx: &AsyncApp, secs: u64, mut pred: impl FnMut() -> bool) -> bool {
    for _ in 0..(secs * 20) {
        if pred() {
            return true;
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    pred()
}

async fn smoke(cx: AsyncApp, state: gpui::Entity<AppState>) {
    let Some((tid, h)) = cx.update(|cx| {
        let tid = app::new_tab(&state, cx).ok()?;
        let h = state.read(cx).ws.terminal(tid).cloned()?;
        Some((tid, h))
    }) else {
        return fail(&cx, "could not create tab");
    };
    let initial = GridSize {
        cols: 80,
        lines: 24,
    };
    if !wait_until(&cx, 20, || h.with_model(|m| m.size()) != initial).await {
        return fail(&cx, "view never laid out / resized the terminal");
    }
    println!(
        "ok: view resized terminal to {:?}",
        h.with_model(|m| m.size())
    );
    h.write(b"echo hi\r");
    if !wait_until(&cx, 40, || h.with_model(|m| m.screen_has_line("hi"))).await {
        return fail(&cx, "'hi' never appeared in the grid");
    }
    println!("ok: 'hi' in grid");

    let detached = cx.update(|cx| app::detach(&state, tid, cx));
    if detached.is_none() {
        return fail(&cx, "detach failed");
    }
    let before = PAINTS.load(Ordering::Relaxed);
    cx.background_executor()
        .timer(Duration::from_millis(1500))
        .await;
    let alive = |h: &TerminalHandle| h.is_alive();
    if !alive(&h) {
        return fail(&cx, "pty died after detach");
    }
    h.write(b"echo moved\r");
    if !wait_until(&cx, 20, || h.with_model(|m| m.screen_has_line("moved"))).await {
        return fail(&cx, "no output while detached");
    }
    let (win_count, same) = cx.update(|cx| {
        let s = state.read(cx);
        (
            s.ws.windows().len(),
            s.ws.window_of(tid) != Some(MAIN_WINDOW)
                && s.ws.terminal(tid).is_some_and(|t| t.same_as(&h)),
        )
    });
    if win_count != 2 || !same {
        return fail(&cx, "layout wrong after detach");
    }
    if PAINTS.load(Ordering::Relaxed) <= before {
        return fail(&cx, "no paints after detach");
    }
    println!(
        "ok: detached, alive, output continues, paints={}",
        PAINTS.load(Ordering::Relaxed)
    );

    if !cx.update(|cx| app::redock(&state, tid, cx)) {
        return fail(&cx, "redock failed");
    }
    cx.background_executor()
        .timer(Duration::from_millis(1500))
        .await;
    let ok = cx.update(|cx| {
        let s = state.read(cx);
        s.ws.windows().len() == 1 && s.ws.window_of(tid) == Some(MAIN_WINDOW)
    });
    if !ok || !h.is_alive() {
        return fail(&cx, "layout/pty wrong after redock");
    }
    if !h.with_model(|m| m.screen_has_line("hi") && m.screen_has_line("moved")) {
        return fail(&cx, "scrollback/screen lost across re-dock");
    }
    println!("ok: re-docked, pty alive, earlier output intact");
    if let Err(e) = smoke12(&cx).await {
        return fail(&cx, &e);
    }
    cx.update(|cx| cx.quit());
}

/// Smoke steps for 1.2: cards, screencast panel (if a browser exists), webview.
async fn smoke12(cx: &AsyncApp) -> Result<(), String> {
    // Cards: window renders, expand toggle works.
    let before = CARD_RENDERS.load(Ordering::Relaxed);
    let cards = cx
        .update(app::open_cards_window)
        .await
        .map_err(|e| format!("cards window: {e:#}"))?;
    if !wait_until(cx, 15, || CARD_RENDERS.load(Ordering::Relaxed) > before).await {
        return Err("cards never rendered".into());
    }
    let r = CARD_RENDERS.load(Ordering::Relaxed);
    cx.update(|cx| {
        cards.update(cx, |v, _, cx| {
            v.toggle(cx);
            v.act("accepted", cx);
        })
    })
    .map_err(|e| format!("cards update: {e:#}"))?;
    if !wait_until(cx, 10, || CARD_RENDERS.load(Ordering::Relaxed) > r).await {
        return Err("cards did not re-render after expand".into());
    }
    if !cx
        .update(|cx| cards.read_with(cx, |v, _| v.expanded()))
        .unwrap_or(false)
    {
        return Err("expand toggle did not stick".into());
    }
    println!("ok: cards rendered, expand toggle works");

    // Screencast panel.
    match find_browser() {
        None => println!("skip: no Chromium-family browser found, screencast not exercised"),
        Some(exe) => {
            let headed = std::env::var_os("KILN_HEADED").is_some();
            let panel = app::open_browser_panel(cx, exe, app::DEMO_URL.to_string(), headed)
                .await
                .map_err(|e| format!("browser panel: {e:#}"))?;
            let (session, pid) = cx
                .update(|cx| panel.read_with(cx, |v, _| (v.session().clone(), v.browser().pid())))
                .map_err(|e| format!("panel read: {e:#}"))?;
            if !wait_until(cx, 30, || session.frame_count() >= 1).await {
                return Err(format!("no screencast frame; error: {:?}", session.error()));
            }
            if !wait_until(cx, 15, || FRAME_PAINTS.load(Ordering::Relaxed) > 0).await {
                return Err("frame received but never painted".into());
            }
            println!(
                "ok: screencast frames={}, painted, browser pid {pid}",
                session.frame_count()
            );
            let meta = session.latest().map(|f| f.meta).ok_or("no latest frame")?;
            if meta.device_width <= 0.0 {
                return Err("bad frame metadata".into());
            }
            screencast::dispatch_click(&session, 30.0, 30.0);
            let mut clicked = false;
            for _ in 0..100 {
                let rx = session.request("Target.getTargets", serde_json::json!({}), false);
                if let Ok(Ok(v)) = rx.recv_async().await {
                    clicked = v["targetInfos"]
                        .as_array()
                        .is_some_and(|a| a.iter().any(|t| t["title"] == "clicked"));
                }
                if clicked {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
            }
            if !clicked {
                return Err("dispatched click did not reach the page".into());
            }
            println!("ok: click dispatched and page reacted");
            let exited = cx.update(|cx| {
                panel.update(cx, |v, _, _| {
                    v.browser().kill();
                    v.browser().exited()
                })
            });
            if !exited.unwrap_or(false) {
                return Err("browser still running after kill".into());
            }
            println!("ok: browser killed");
        }
    }

    // Webview helper: lazily spawned, loads a page, exits.
    let html = std::env::temp_dir().join("kiln-spike-smoke.html");
    std::fs::write(&html, "<!doctype html><title>t</title><h1>kiln</h1>")
        .map_err(|e| e.to_string())?;
    let mut child = webview::spawn_window(&html, true).map_err(|e| format!("{e:#}"))?;
    let res = cx
        .background_executor()
        .spawn(async move { webview::wait_ok(&mut child, Duration::from_secs(60)) })
        .await;
    res.map_err(|e| format!("webview: {e:#}"))?;
    println!("ok: webview opened an HTML file");
    Ok(())
}

fn arg_value(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn main() -> ExitCode {
    env_logger::init();
    let args: Vec<String> = std::env::args().collect();
    // Webview helper mode: runs a tao + wry window and never starts GPUI.
    if let Some(path) = arg_value(&args, webview::FLAG) {
        let exit_on_load = args.iter().any(|a| a == webview::EXIT_ON_LOAD);
        webview::run_window(std::path::Path::new(&path), exit_on_load);
    }
    let smoke_mode = args.iter().any(|a| a == "--smoke");
    let headed = args.iter().any(|a| a == "--headed") || std::env::var_os("KILN_HEADED").is_some();
    let html = arg_value(&args, "--html");
    let browser_url = args
        .iter()
        .any(|a| a == "--browser")
        .then(|| arg_value(&args, "--browser").unwrap_or_else(|| app::DEMO_URL.to_string()));
    let cards = args.iter().any(|a| a == "--cards");
    application().run(move |cx: &mut App| {
        let state = app::new_state(cx);
        app::open_main_window(state.clone(), cx);
        cx.activate(true);
        if smoke_mode {
            cx.spawn(async move |cx| {
                // Hard timeout so a hang never blocks CI.
                let watchdog = cx.clone();
                let guard = cx.spawn(async move |cx| {
                    cx.background_executor()
                        .timer(Duration::from_secs(150))
                        .await;
                    fail(&watchdog, "timeout");
                });
                smoke(cx.clone(), state).await;
                drop(guard);
            })
            .detach();
            return;
        }
        if let Some(p) = &html {
            if let Err(e) = webview::spawn_window(std::path::Path::new(p), false) {
                log::error!("webview: {e:#}");
            }
        }
        if cards {
            app::open_cards_window(cx).detach_and_log_err(cx);
        }
        if let Some(url) = browser_url.clone() {
            app::start_browser_panel(url, headed, cx);
        }
        if let Err(e) = app::new_tab(&state, cx) {
            log::error!("could not start a shell: {e:#}");
            cx.quit();
        }
    });
    browser::kill_all();
    if FAILED.load(Ordering::SeqCst) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
