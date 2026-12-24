use super::*;
use std::cell::Cell;

/// Step 12, status bar (8.2, 19.1): a Scratch Session whose fake agent asks for permission shows
/// first as "needs you" and the chip's panel lists it; completing the call clears it. Two
/// transcript messages (one written twice) give the usage item, an open Decision card gives the
/// "1 decision" chip, and that chip opens the card panel on the Decisions.
///
/// At `let usage: Vec<String> = area.read_with(cx, |a, _|`: 100 + 20 + 1000 for msg_1 once, 50 + 30
/// for msg_2.
///
/// At `if area.read_with(cx, |a, _| a.cards_open())`: Nothing opened by itself.
///
/// At `fs::write(dir.join("proceed"), …`: Completing the tool call clears the wait; running
/// Sessions have no chip.
///
/// At `let feed = window.read_with(cx, |w, _| …`: The log is closed until asked for.
///
/// At `let opened = Instant::now();`: A log closed before it painted says when: after its idle
/// time, no frame was drawn.
///
/// At `let now = items(cx);`: The Decisions chip opens the panel on the Decisions.
pub(super) async fn ticker_step(
    cx: &mut AsyncWindowContext,
    view: &Entity<AppView>,
    area: &Entity<TerminalArea>,
    env: &SmokeEnv,
    ws_root: &Path,
) {
    use crate::cards_model::{CardFilter, PanelTarget};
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
        ..Default::default()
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
    wait_for(cx, "the usage totals", |cx| {
        area.read_with(cx, |a, _| a.usage().total.week.total() > 0)
    })
    .await;
    let got = items(cx);
    let texts: Vec<(TickerKind, &str)> = got.iter().map(|i| (i.kind, i.text.as_str())).collect();
    let want = [
        (TickerKind::NeedsYou, "Needs you \u{b7} Scratch"),
        (TickerKind::Decisions, "1 decision"),
    ];
    if texts != want {
        fail(&format!("unexpected Ticker items: {texts:?}"));
    }
    let usage: Vec<String> = area.read_with(cx, |a, _| {
        let now = kiln_core::time::OffsetDateTime::now_utc();
        crate::status_bar_model::segments(a.usage(), None, now)
            .into_iter()
            .map(|s| s.text())
            .collect()
    });
    if usage != ["\u{2191} in 1.1k \u{2193} out 50 87% cached"] {
        fail(&format!("unexpected usage section: {usage:?}"));
    }
    if got[0].dot != Some(Dot::Waiting) {
        fail("the needs-you item has no waiting dot");
    }
    wait_for(cx, "the Ticker strip paint", |_| has_painted("ticker")).await;
    println!(
        "smoke: Ticker shows the Session first as needing you, 1 decision, and tokens in 1.1k out 50"
    );
    if area.read_with(cx, |a, _| a.cards_open()) {
        fail("the card panel opened by itself");
    }
    let window = view
        .read_with(cx, |v, _| v.main_window().cloned())
        .unwrap_or_else(|| fail("the main window is missing"));
    let (ticker, panel) =
        window.read_with(cx, |w, _| (w.ticker().clone(), w.cards_panel().clone()));
    ticker.update(cx, |t, tcx| {
        t.perform(TickerAction::Open(PanelTarget::NeedsYou), tcx)
    });
    wait_for(cx, "the card panel paint", |_| has_painted("cards-panel")).await;
    let needs = area.read_with(cx, |a, _| a.needs_you());
    let listed = panel.read_with(cx, |p, cx| p.showing(PanelTarget::NeedsYou, cx));
    if !listed || needs.len() != 1 || needs[0].message != "Claude needs your permission to use Bash"
    {
        fail(&format!("needs-you panel: open {listed}, rows {needs:?}"));
    }
    area.update(cx, |a, acx| a.set_cards_open(false, acx));

    fs::write(dir.join("proceed"), "").unwrap_or_else(|e| fail(&e.to_string()));
    wait_for(cx, "the wait to clear", |cx| {
        !items(cx).iter().any(|i| i.kind == TickerKind::NeedsYou)
    })
    .await;
    let feed = window.read_with(cx, |w, _| w.feed().clone());
    wait_for(cx, "a step to open the activity log on", |cx| {
        feed.read_with(cx, |f, cx| f.has_steps(cx))
    })
    .await;
    cx.update(|w, app| feed.update(app, |f, fcx| f.toggle(w, fcx)))
        .unwrap_or_else(|e| fail(&e.to_string()));
    let opened = Instant::now();
    let closed = Cell::new(None);
    wait_for_or(
        cx,
        |cx| {
            if closed.get().is_none() && !feed.read_with(cx, |f, _| f.is_open()) {
                closed.set(Some(opened.elapsed()));
            }
            has_painted("activity-feed")
        },
        || match closed.get() {
            Some(t) => format!("the activity feed did not paint: closed {t:.1?} after opening"),
            None => "the activity feed did not paint, though it stayed open".into(),
        },
    )
    .await;
    println!("smoke: Ticker cleared the wait after PostToolUse");

    let now = items(cx);
    let badge = now
        .iter()
        .find(|i| i.kind == TickerKind::Decisions)
        .unwrap_or_else(|| fail("the Decisions badge is missing"));
    if badge.action != TickerAction::Open(PanelTarget::Cards(CardFilter::Decisions)) {
        fail(&format!("badge action: {:?}", badge.action));
    }
    ticker.update(cx, |t, tcx| t.perform(badge.action, tcx));
    let open = area.read_with(cx, |a, _| a.cards_open());
    let shown = panel.read_with(cx, |p, cx| p.views(cx));
    if !open || shown.is_empty() || shown.iter().any(|v| v.kind != CardKind::Decision) {
        fail(&format!("badge click: open {open}, cards {shown:?}"));
    }
    println!("smoke: the decisions chip opened the card panel on the Decisions");
    area.update(cx, |a, acx| a.set_cards_open(false, acx));
    panel.update(cx, |p, pcx| p.set_filter(CardFilter::All, pcx));
    area.update(cx, |a, acx| a.close_all(acx));
}
