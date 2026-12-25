use super::*;

/// Step 8, Primer and drift: a Ticket Session's agent gets the Primer at `SessionStart`, then
/// prompts about another Ticket: one open drift card, and resolving `rebind` rebinds the Session.
///
/// At `if let Some(s) = ended`: Exit code 3: the hook did not print the Primer with the Ticket
/// ID; 4: it printed too much.
pub(super) async fn drift(
    cx: &mut AsyncWindowContext,
    area: &Entity<TerminalArea>,
    env: &SmokeEnv,
    ws_root: &Path,
) {
    let ws = Workspace::open(ws_root).unwrap_or_else(|e| fail(&e.to_string()));
    let first = create_ticket(&ws, "Smoke first", None).unwrap_or_else(|e| fail(&e.to_string()));
    let second = create_ticket(&ws, "Smoke second", None).unwrap_or_else(|e| fail(&e.to_string()));
    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&e.to_string()));
    let mut settings = Settings::load_from(&env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    let marker = env.root.join("smoke-drift-agent.done");
    settings.agent_command = format!(
        "\"{}\" --smoke-agent {} --smoke-stay {} \"{}\"",
        exe.display(),
        second.id,
        std::process::id(),
        marker.display()
    );
    let id = area
        .update(cx, |a, acx| {
            a.start_session_with(
                MAIN_WINDOW,
                &settings,
                Binding::Ticket(first.id.to_string()),
                acx,
            )
        })
        .unwrap_or_else(|e| fail(&format!("could not start the Ticket Session: {e}")));
    let mut index = Index::open(&ws, &env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    let mut ended = None;
    wait_for(cx, "the Ticket Session's prompt", |_| {
        let _ = index.sync_sessions(&env.dirs, &settings.external_prefixes);
        ended = index
            .session(id.as_str())
            .ok()
            .filter(|s| s.state == SessionState::Ended);
        marker.is_file() || ended.is_some()
    })
    .await;
    if let Some(s) = ended {
        fail(&format!(
            "the fake agent saw a bad Primer (exit {:?})",
            s.exit_code
        ));
    }
    let primer = env.dirs.primers_dir().join(format!("{id}.md"));
    if !fs::read_to_string(&primer).is_ok_and(|t| t.contains(&first.id.to_string())) {
        fail("the Primer file lacks the Ticket ID");
    }
    let key = workspace_key_of(&ws);
    let store = CardStore::new(env.dirs.cards_file());
    wait_for(cx, "the drift card", |_| {
        let _ = index.sync_sessions(&env.dirs, &settings.external_prefixes);
        store.open_for(&key).is_ok_and(|c| !c.is_empty())
    })
    .await;
    let open = store
        .open_for(&key)
        .unwrap_or_else(|e| fail(&e.to_string()));
    if open.len() != 1 || !open[0].title.contains(&second.id.to_string()) {
        fail(&format!("expected one drift card, got {open:?}"));
    }
    resolve_card(&ws, &env.dirs, &open[0].id, "rebind").unwrap_or_else(|e| fail(&e.to_string()));
    let _ = index.sync_sessions(&env.dirs, &settings.external_prefixes);
    let bound = index
        .session(id.as_str())
        .map(|s| s.binding)
        .unwrap_or_else(|e| fail(&e.to_string()));
    if bound != Binding::Ticket(second.id.to_string()) {
        fail(&format!("Session not rebound: {bound:?}"));
    }
    println!(
        "smoke: Primer printed at SessionStart; drift card raised and resolved, Session {id} rebound to {}",
        second.id
    );
    wait_for(cx, "the tab title after the rebind", |cx| {
        area.read_with(cx, |a, _| {
            let l = a.layout();
            l.terminal_ids()
                .iter()
                .filter_map(|t| l.tab(*t))
                .any(|tab| a.tab_label(tab).starts_with(&second.id.to_string()))
        })
    })
    .await;
    area.update(cx, |a, acx| a.close_all(acx));
}
