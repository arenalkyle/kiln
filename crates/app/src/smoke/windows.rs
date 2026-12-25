use super::*;
use crate::terminal_area::DragSource;
use kiln_core::layout::DropZone;

/// A drag released outside every window, on a platform that does not tell positions.
fn nowhere() -> DragSource {
    DragSource {
        window: MAIN_WINDOW,
        screen: None,
    }
}

pub(super) fn os_windows(cx: &mut AsyncWindowContext) -> usize {
    cx.update(|_, cx| cx.windows().len())
        .unwrap_or_else(|e| fail(&e.to_string()))
}

/// Multi-window: drag a streaming tab out of the window, check the scrolled-up viewport, re-dock
/// through the window-close path, then drag out again and drop it back on a pane.
/// At `let view = ||`: The viewport, for the failure message: it tells a resize (size) from
/// scrolled input (offset alone) from a cleared scrollback (history).
///
/// At `let paints = …`: Dragged out (what releasing a tab outside the window runs): a second OS
/// window appears, the pty is untouched.
///
/// At `t.write(CR.as_bytes());`: Output continues while detached; the scrolled-up viewport must not
/// move.
///
/// At `let os = area`: Re-dock through the window-close path (what the title-bar X runs).
///
/// At `let other = area.update(cx, |a, cx|`: Out again, and dropped back on an edge of a main pane
/// (what a drag back runs).
pub(super) async fn detached_windows(cx: &mut AsyncWindowContext, area: &Entity<TerminalArea>) {
    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&e.to_string()));
    let spec = TabSpec {
        title: "stream".into(),
        program: Some(exe.display().to_string()),
        args: vec!["--smoke-stream".into()],
        cwd: None,
        doc: None,
        diff: None,
        file: None,
        graph: None,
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
    t.with_model(|m| m.scroll_lines(100));
    let (top, offset) = t.with_model(|m| (m.visible_top_line(), m.display_offset()));
    if !top.starts_with("stream ") || offset != 100 {
        fail(&format!(
            "could not scroll up (top {top:?}, offset {offset})"
        ));
    }
    println!("smoke: stream program running, scrolled up to {top:?}");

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

    let paints = PAINTS.load(std::sync::atomic::Ordering::Relaxed);
    let wid = area
        .update(cx, |a, cx| a.drag_out(id, nowhere(), cx))
        .unwrap_or_else(|| fail("drag-out refused"));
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
        fail("drag-out changed the terminal set");
    }
    if t.with_model(|m| m.visible_top_line()) != top {
        fail(&format!(
            "drag-out moved the scrolled-up viewport (before: {before}; after: {})",
            view()
        ));
    }
    println!("smoke: detached to a second window (2 OS windows)");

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

    let other = area.update(cx, |a, cx| {
        a.new_tab(MAIN_WINDOW, cx);
        a.active_terminal(MAIN_WINDOW)
            .unwrap_or_else(|| fail("no second terminal"))
    });
    area.update(cx, |a, cx| a.drag_out(id, nowhere(), cx))
        .unwrap_or_else(|| fail("second drag-out refused"));
    wait_for(cx, "two OS windows again", |cx| os_windows(cx) == 2).await;
    area.update(cx, |a, cx| {
        let pane = a
            .layout()
            .pane_of(other)
            .unwrap_or_else(|| fail("second terminal left the main window"));
        a.drop_tab(id, (MAIN_WINDOW, pane, DropZone::Right), None, cx);
    });
    wait_for(cx, "one OS window after the drop", |cx| os_windows(cx) == 1).await;
    let s = area.read_with(cx, |a, _| a.summary());
    if s.panes != 2 || s.terminals != 2 || s.alive != 2 || !t.is_alive() {
        fail("the drop back did not split the main window");
    }
    println!("smoke: dragged out and dropped back as a split");

    area.update(cx, |a, cx| a.close_all(cx));
    wait_for(cx, "back to one window", |cx| os_windows(cx) == 1).await;
}
