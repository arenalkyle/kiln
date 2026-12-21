use super::*;

pub(super) fn os_windows(cx: &mut AsyncWindowContext) -> usize {
    cx.update(|_, cx| cx.windows().len())
        .unwrap_or_else(|e| fail(&e.to_string()))
}

// 6. Multi-window: detach a streaming tab, check the scrolled-up viewport, re-dock through
// the window-close path, save and restore a layout with a detached window.
pub(super) async fn detached_windows(
    cx: &mut AsyncWindowContext,
    area: &Entity<TerminalArea>,
    env: &SmokeEnv,
) {
    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&e.to_string()));
    let spec = TabSpec {
        title: "stream".into(),
        program: Some(exe.display().to_string()),
        args: vec!["--smoke-stream".into()],
        cwd: None,
        doc: None,
        diff: None,
    };
    let id = area
        .update(cx, |a, cx| a.open_tab(MAIN_WINDOW, spec, cx))
        .unwrap_or_else(|| fail("could not start the stream program"));
    let t = area
        .read_with(cx, |a, _| a.terminal(id))
        .unwrap_or_else(|| fail("stream terminal missing"));
    wait_for(cx, "marker and 400 lines", |_| {
        t.with_model(|m| m.has_line_anywhere("kiln-smoke-marker") && m.history_size() >= 150)
    })
    .await;
    // Scroll up into history, as a user reading old output would.
    t.with_model(|m| m.scroll_lines(100));
    let (top, offset) = t.with_model(|m| (m.visible_top_line(), m.display_offset()));
    if !top.starts_with("stream ") || offset != 100 {
        fail(&format!(
            "could not scroll up (top {top:?}, offset {offset})"
        ));
    }
    println!("smoke: stream program running, scrolled up to {top:?}");

    // The viewport, for the failure message: it tells a resize (size) from scrolled input
    // (offset alone) from a cleared scrollback (history).
    let view = || {
        t.with_model(|m| {
            format!(
                "top {:?}, offset {}, history {}, size {}x{}",
                m.visible_top_line(),
                m.display_offset(),
                m.history_size(),
                m.size().cols,
                m.size().lines
            )
        })
    };
    let before = view();

    // Detach: a second OS window appears, the pty is untouched.
    let paints = PAINTS.load(std::sync::atomic::Ordering::Relaxed);
    let wid = area
        .update(cx, |a, cx| a.detach(id, cx))
        .unwrap_or_else(|| fail("detach refused"));
    wait_for(cx, "two OS windows", |cx| {
        os_windows(cx) == 2 && area.read_with(cx, |a, _| a.window_handle(wid).is_some())
    })
    .await;
    wait_for(cx, "detached window paint", |_| {
        PAINTS.load(std::sync::atomic::Ordering::Relaxed) > paints
    })
    .await;
    let s = area.read_with(cx, |a, _| a.summary());
    if s.windows != 2 || s.terminals != 1 || s.alive != 1 || !t.is_alive() {
        fail("detach changed the terminal set");
    }
    if t.with_model(|m| m.visible_top_line()) != top {
        fail(&format!(
            "detach moved the scrolled-up viewport (before: {before}; after: {})",
            view()
        ));
    }
    println!("smoke: detached to a second window (2 OS windows)");

    // Output continues while detached; the scrolled-up viewport must not move.
    t.write(CR.as_bytes());
    let paints = PAINTS.load(std::sync::atomic::Ordering::Relaxed);
    let mut samples = 0u32;
    let mut waited = Duration::ZERO;
    while !t.with_model(|m| m.has_line_anywhere("stream done")) {
        if waited >= TIMEOUT {
            fail("the stream did not finish while detached");
        }
        let (now, off) = t.with_model(|m| (m.visible_top_line(), m.display_offset()));
        if now != top || off < 100 {
            fail(&format!(
                "viewport moved while streaming: {now:?} at offset {off}"
            ));
        }
        samples += 1;
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
        waited += Duration::from_millis(20);
    }
    let (hist, now) = t.with_model(|m| (m.history_size(), m.visible_top_line()));
    let frames = PAINTS.load(std::sync::atomic::Ordering::Relaxed) - paints;
    if now != top || hist < 12_000 || frames == 0 {
        fail(&format!(
            "after streaming: top {now:?}, history {hist}, frames {frames}"
        ));
    }
    println!("smoke: streamed while detached ({samples} samples, {frames} frames, history {hist})");

    // Re-dock through the window-close path (what the title-bar X runs).
    let os = area
        .read_with(cx, |a, _| a.window_handle(wid))
        .unwrap_or_else(|| fail("detached window handle missing"));
    area.update(cx, |a, cx| a.window_closed(wid, cx));
    cx.update(|_, cx| {
        let _ = os.update(cx, |_, window, _| window.remove_window());
    })
    .unwrap_or_else(|e| fail(&e.to_string()));
    wait_for(cx, "one OS window after re-dock", |cx| os_windows(cx) == 1).await;
    let in_main = area.read_with(cx, |a, _| a.windows().main().terminal_ids());
    if in_main != vec![id] || !t.is_alive() {
        fail("re-dock lost the terminal or killed its program");
    }
    let (kept, same_top, hist_after) = t.with_model(|m| {
        (
            m.has_line_anywhere("kiln-smoke-marker") && m.has_line_anywhere("stream done"),
            m.visible_top_line() == top,
            m.history_size(),
        )
    });
    if !kept || !same_top || hist_after < hist {
        fail("scrollback or viewport changed across re-dock");
    }
    println!("smoke: re-docked via window close, pty alive, scrollback intact");

    // A layout saved with a detached window restores both windows.
    let wid = area
        .update(cx, |a, cx| a.detach(id, cx))
        .unwrap_or_else(|| fail("second detach refused"));
    wait_for(cx, "second window", |cx| {
        os_windows(cx) == 2 && area.read_with(cx, |a, _| a.window_handle(wid).is_some())
    })
    .await;
    area.update(cx, |a, cx| a.save_layout("smoke-windows", cx));
    let store = LayoutStore::new(&env.dirs);
    for name in ["smoke-windows", LAST_LAYOUT] {
        let saved = store
            .load(name)
            .unwrap_or_else(|e| fail(&e.to_string()))
            .unwrap_or_else(|| fail("layout not saved"));
        if saved.windows.len() != 1 || saved.spawn_specs().len() != 1 {
            fail(&format!("layout {name} lacks the detached window"));
        }
    }
    area.update(cx, |a, cx| a.close_all(cx));
    wait_for(cx, "windows closed by close all", |cx| os_windows(cx) == 1).await;
    area.update(cx, |a, cx| a.load_layout("smoke-windows", cx));
    wait_for(cx, "layout with a detached window restored", |cx| {
        let s = area.read_with(cx, |a, _| a.summary());
        os_windows(cx) == 2 && s.windows == 2 && s.terminals == 1 && s.alive == 1
    })
    .await;
    println!("smoke: layout with a detached window loaded (2 OS windows)");
    area.update(cx, |a, cx| a.close_all(cx));
    wait_for(cx, "back to one window", |cx| os_windows(cx) == 1).await;
}
