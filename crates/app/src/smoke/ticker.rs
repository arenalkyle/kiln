use super::*;

/// Step 12, Ticker (8.2): a Scratch Session whose fake agent asks for permission shows first as
/// "needs you"; completing the call clears it. Two transcript messages (one written twice) give
/// the usage item, an open Decision card gives the "1 decisions" badge, and the badge's action
/// opens the cards popover with the Decisions filter.
pub(super) async fn ticker_step(
    cx: &mut AsyncWindowContext,
    view: &Entity<AppView>,
    area: &Entity<TerminalArea>,
    env: &SmokeEnv,
    ws_root: &Path,
) {
    use crate::cards_model::CardFilter;
    use crate::ticker_model::{Dot, TickerAction, TickerKind};
    use kiln_core::cards::{Card, CardKind};

    let dir = env.root.join("smoke-ticker");
    fs::create_dir_all(&dir).unwrap_or_else(|e| fail(&e.to_string()));
    let ws = Workspace::open(ws_root).unwrap_or_else(|e| fail(&e.to_string()));
    let key = workspace_key_of(&ws);
    let store = CardStore::new(env.dirs.cards_file());
    let mut decision = Card::new(CardKind::Decision, "Smoke decision", key.clone());
    decision.body_md = "Pick one.".into();
    decision.options = vec![kiln_core::cards::CardOption {
        key: "ok".into(),
        label: "Ok".into(),
    }];
    store
        .append_created(&decision)
        .unwrap_or_else(|e| fail(&e.to_string()));

    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&e.to_string()));
    let mut settings = Settings::load_from(&env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    settings.agent_command = format!(
        "\"{}\" --smoke-agent --smoke-ticker \"{}\"",
        exe.display(),
        dir.display()
    );
    area.update(cx, |a, _| a.set_cwd(ws_root.to_path_buf()));
    area.update(cx, |a, acx| {
        a.start_session_with(MAIN_WINDOW, &settings, Binding::Scratch, acx)
    })
    .unwrap_or_else(|e| fail(&format!("could not start the Ticker Session: {e}")));

    let items = |cx: &mut AsyncWindowContext| area.read_with(cx, |a, _| a.ticker_items());
    wait_for(cx, "the Ticker to show the Session as needing you", |cx| {
        items(cx)
            .first()
            .is_some_and(|i| i.kind == TickerKind::NeedsYou)
    })
    .await;
    wait_for(cx, "the Ticker's usage item", |cx| {
        items(cx).iter().any(|i| i.kind == TickerKind::Usage)
    })
    .await;
    let got = items(cx);
    let texts: Vec<(TickerKind, &str)> = got.iter().map(|i| (i.kind, i.text.as_str())).collect();
    let want = [
        (
            TickerKind::NeedsYou,
            "! Scratch needs you: Claude needs your permission to use Bash",
        ),
        (TickerKind::Decisions, "1 decisions"),
        // 100 + 20 + 1000 for msg_1 once, 50 + 30 for msg_2.
        (TickerKind::Usage, "today 1.2k \u{b7} 7d 1.2k"),
    ];
    if texts != want {
        fail(&format!("unexpected Ticker items: {texts:?}"));
    }
    if got[0].dot != Some(Dot::Waiting) {
        fail("the needs-you item has no waiting dot");
    }
    wait_for(cx, "the Ticker strip paint", |_| has_painted("ticker")).await;
    println!(
        "smoke: Ticker shows the Session first as needing you, 1 decisions, and usage today 1.2k"
    );

    // Completing the tool call clears the wait; the Session shows as running its last tool.
    fs::write(dir.join("proceed"), "").unwrap_or_else(|e| fail(&e.to_string()));
    wait_for(cx, "the wait to clear", |cx| {
        let now = items(cx);
        !now.iter().any(|i| i.kind == TickerKind::NeedsYou)
            && now.iter().any(|i| i.kind == TickerKind::Running)
    })
    .await;
    let now = items(cx);
    let running = now.iter().find(|i| i.kind == TickerKind::Running);
    if !running.is_some_and(|i| {
        i.text.starts_with("Scratch ") && i.text.ends_with("Bash ls \u{b7} 1 blocked")
    }) {
        fail(&format!("unexpected running item: {running:?}"));
    }
    wait_for(cx, "the activity feed to paint", |_| {
        has_painted("activity-feed")
    })
    .await;
    println!(
        "smoke: Ticker cleared the wait after PostToolUse, Session running with Bash ls, 1 blocked call"
    );

    // The Decisions badge opens the popover with the Decisions filter.
    let badge = now
        .iter()
        .find(|i| i.kind == TickerKind::Decisions)
        .unwrap_or_else(|| fail("the Decisions badge is missing"));
    if badge.action != TickerAction::OpenCards(CardFilter::Decisions) {
        fail(&format!("badge action: {:?}", badge.action));
    }
    let window = view
        .read_with(cx, |v, _| v.main_window().cloned())
        .unwrap_or_else(|| fail("the main window is missing"));
    let (ticker, panel) =
        window.read_with(cx, |w, _| (w.ticker().clone(), w.cards_panel().clone()));
    ticker.update(cx, |t, tcx| t.perform(badge.action, tcx));
    let open = area.read_with(cx, |a, _| a.cards_open());
    let shown = panel.read_with(cx, |p, cx| p.views(cx));
    if !open || shown.is_empty() || shown.iter().any(|v| v.kind != CardKind::Decision) {
        fail(&format!("badge click: open {open}, cards {shown:?}"));
    }
    println!("smoke: the decisions badge opened the cards popover with the Decisions filter");
    area.update(cx, |a, acx| a.set_cards_open(false, acx));
    panel.update(cx, |p, pcx| p.set_filter(CardFilter::All, pcx));
    area.update(cx, |a, acx| a.close_all(acx));
}
