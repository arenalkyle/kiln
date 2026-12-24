use gpui::{Focusable, Keystroke};
use kiln_core::cdp::Status;
use kiln_core::cdp::fake::{FakeBrowser, JPEG};
use serde_json::Value;

use super::*;

/// The screencast panel (12.2) against a fake browser, so no Chromium is needed: a frame is
/// painted and acked, keys reach the page only after take-over, and closing the panel stops the
/// screencast.
///
/// At `cx.update(|window, cx|`: Focused but not taken over: nothing typed reaches the page.
pub(super) async fn browser_panel(
    cx: &mut AsyncWindowContext,
    area: &Entity<TerminalArea>,
    env: &SmokeEnv,
) {
    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&e.to_string()));
    let mut settings = Settings::load_from(&env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    settings.agent_command = format!("\"{}\" --smoke-agent --smoke-hold", exe.display());
    area.update(cx, |a, acx| {
        a.start_session_with(MAIN_WINDOW, &settings, Binding::Scratch, acx)
    })
    .unwrap_or_else(|e| fail(&format!("could not start the Session: {e}")));
    let mut terminal = None;
    wait_for(cx, "the Session tab", |cx| {
        terminal = area.read_with(cx, |a, _| {
            let l = a.layout();
            l.terminal_ids().into_iter().find(|t| {
                l.tab(*t)
                    .is_some_and(|tab| a.tab_label(tab).starts_with("Scratch"))
            })
        });
        terminal.is_some()
    })
    .await;
    let terminal = terminal.unwrap_or_else(|| fail("no Session tab"));

    let fake = FakeBrowser::start().unwrap_or_else(|e| fail(&e.to_string()));
    let endpoint = fake.endpoint.clone();
    area.update(cx, |a, acx| {
        a.smoke_link_browser(terminal, endpoint);
        a.toggle_browser_panel(terminal, acx);
    });
    let panel = area
        .read_with(cx, |a, _| a.browser_panel(terminal).cloned())
        .unwrap_or_else(|| fail("the browser panel did not open"));
    let mut got: Vec<Value> = Vec::new();
    received(cx, &fake, &mut got, "Target.setDiscoverTargets").await;
    fake.open_page("a", "about:blank");
    received(cx, &fake, &mut got, "Page.startScreencast").await;
    fake.frame("a", 1, JPEG);
    received(cx, &fake, &mut got, "Page.screencastFrameAck").await;
    wait_for(cx, "a painted frame", |cx| {
        has_painted("browser-frame")
            && panel.read_with(cx, |p, _| p.has_frame() && *p.status() == Status::Live)
    })
    .await;
    println!("smoke: screencast frame painted and acked");

    cx.update(|window, cx| {
        let focus = panel.focus_handle(cx);
        window.focus(&focus, cx);
        window.dispatch_keystroke(keystroke("x"), cx);
        panel.update(cx, |p, cx| p.set_takeover(true, window, cx));
    })
    .unwrap_or_else(|e| fail(&e.to_string()));
    cx.update(|window, cx| window.dispatch_keystroke(keystroke("y"), cx))
        .unwrap_or_else(|e| fail(&e.to_string()));
    received(cx, &fake, &mut got, "Input.dispatchKeyEvent").await;
    let typed = got
        .iter()
        .find(|v| v["method"] == "Input.dispatchKeyEvent")
        .and_then(|v| v["params"]["key"].as_str());
    if typed != Some("y") {
        fail(&format!("unexpected first key in the page: {typed:?}"));
    }
    println!("smoke: keys reach the page only after take-over");

    got.clear();
    area.update(cx, |a, acx| a.toggle_browser_panel(terminal, acx));
    received(cx, &fake, &mut got, "Page.stopScreencast").await;
    println!("smoke: closing the panel stopped the screencast");
    area.update(cx, |a, acx| a.close_all(acx));
}

fn keystroke(key: &'static str) -> Keystroke {
    Keystroke::parse(key).unwrap_or_else(|e| fail(&e.to_string()))
}

/// Waits, without blocking the UI thread, until the fake browser has been sent `method`.
async fn received(
    cx: &mut AsyncWindowContext,
    fake: &FakeBrowser,
    got: &mut Vec<Value>,
    method: &str,
) {
    wait_for(cx, method, |_| {
        got.extend(fake.drain());
        got.iter().any(|v| v["method"] == method)
    })
    .await;
}
