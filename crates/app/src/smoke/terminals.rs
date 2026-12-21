use super::*;
use kiln_core::terminal::TerminalHandle;

/// 5. Terminal area: shell echo, split, save, close all, load.
pub(super) async fn terminals(cx: &mut AsyncWindowContext, view: &Entity<AppView>, env: &SmokeEnv) {
    let area = view
        .read_with(cx, |v, _| v.terminals().cloned())
        .unwrap_or_else(|| fail("terminal area missing on the main screen"));
    let summary = |cx: &mut AsyncWindowContext, area: &Entity<TerminalArea>| {
        area.read_with(cx, |a, _| a.summary())
    };
    wait_for(cx, "terminal paint", |_| {
        PAINTS.load(std::sync::atomic::Ordering::Relaxed) > 0
    })
    .await;
    wait_for(cx, "one live shell", |cx| {
        let s = summary(cx, &area);
        s.terminals == 1 && s.alive == 1
    })
    .await;
    println!("smoke: terminal area painted with one shell");

    let marker =
        |cx: &mut AsyncWindowContext, area: &Entity<TerminalArea>, index: usize, text: &str| {
            let t = area
                .read_with(cx, |a, _| {
                    a.layout()
                        .terminal_ids()
                        .get(index)
                        .and_then(|id| a.terminal(*id))
                })
                .unwrap_or_else(|| fail("terminal missing"));
            t.write(format!("echo {text}{CR}").as_bytes());
            (t, text.to_string())
        };
    let (t1, text) = marker(cx, &area, 0, "kiln-smoke-marker");
    wait_for_line(cx, "marker in the grid", &t1, &text).await;
    println!("smoke: shell output reached the grid");

    area.update(cx, |a, cx| a.split(MAIN_WINDOW, Axis::Row, cx));
    wait_for(cx, "two panes with live shells", |cx| {
        let s = summary(cx, &area);
        s.panes == 2 && s.terminals == 2 && s.alive == 2
    })
    .await;
    let (t2, text) = marker(cx, &area, 1, "kiln-smoke-second");
    wait_for_line(cx, "marker in the split pane", &t2, &text).await;
    // Each pane is laid out side by side, so both grids were resized below the 100 default.
    wait_for(cx, "both panes resized to their share", |_| {
        [&t1, &t2].iter().all(|t| {
            let cols = t.with_model(|m| m.size().cols);
            (5..GridSize::DEFAULT.cols).contains(&cols)
        })
    })
    .await;
    println!("smoke: split right gave two live terminals");

    area.update(cx, |a, cx| a.save_layout("smoke", cx));
    if !env.dirs.layouts_dir().join("smoke.json").is_file() {
        fail("layout file was not written");
    }
    area.update(cx, |a, cx| a.close_all(cx));
    let s = summary(cx, &area);
    if s.terminals != 0 || !area.read_with(cx, |a, _| a.service().is_empty()) {
        fail("close did not remove the terminals");
    }
    println!("smoke: layout saved, all terminals closed");

    area.update(cx, |a, cx| a.load_layout("smoke", cx));
    wait_for(cx, "layout restored", |cx| {
        let s = summary(cx, &area);
        s.panes == 2 && s.terminals == 2 && s.alive == 2
    })
    .await;
    let last = LayoutStore::new(&env.dirs)
        .load(LAST_LAYOUT)
        .unwrap_or_else(|e| fail(&e.to_string()))
        .unwrap_or_else(|| fail("the last layout was not saved"));
    if last.pane_count() != 2 {
        fail("the last layout does not have two panes");
    }
    println!("smoke: layout loaded with 2 panes");
    area.update(cx, |a, cx| a.close_all(cx));
}

/// Waits for a screen line that is exactly `text`; a timeout prints the screen.
async fn wait_for_line(
    cx: &mut AsyncWindowContext,
    what: &str,
    terminal: &TerminalHandle,
    text: &str,
) {
    let step = Duration::from_millis(50);
    let mut waited = Duration::ZERO;
    while !terminal.with_model(|m| m.screen_has_line(text)) {
        if waited >= TIMEOUT {
            terminal.with_model(|m| {
                for l in 0..m.size().lines as i32 {
                    eprintln!("screen {l:>2} |{}", m.line_text(l));
                }
            });
            fail(&format!("timed out waiting for {what}"));
        }
        cx.background_executor().timer(step).await;
        waited += step;
    }
}
