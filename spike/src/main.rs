use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::{App, AsyncApp};
use gpui_platform::application;
use kiln_spike::app::{self, AppState};
use kiln_spike::term::{GridSize, TerminalHandle};
use kiln_spike::view::PAINTS;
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
    cx.update(|cx| cx.quit());
}

fn main() -> ExitCode {
    env_logger::init();
    let smoke_mode = std::env::args().any(|a| a == "--smoke");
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
                        .timer(Duration::from_secs(90))
                        .await;
                    fail(&watchdog, "timeout");
                });
                smoke(cx.clone(), state).await;
                drop(guard);
            })
            .detach();
        } else if let Err(e) = app::new_tab(&state, cx) {
            log::error!("could not start a shell: {e:#}");
            cx.quit();
        }
    });
    if FAILED.load(Ordering::SeqCst) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
