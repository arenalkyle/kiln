use super::*;

/// Step 7, Sessions: a Scratch Session whose agent is `--smoke-agent` reaches Ended and binds to the
/// External ticket named in its prompt.
pub(super) async fn sessions(
    cx: &mut AsyncWindowContext,
    area: &Entity<TerminalArea>,
    env: &SmokeEnv,
    ws_root: &Path,
) {
    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&e.to_string()));
    let mut settings = Settings::load_from(&env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    settings.agent_command = format!("\"{}\" --smoke-agent", exe.display());
    let id = area
        .update(cx, |a, acx| {
            a.start_session_with(MAIN_WINDOW, &settings, Binding::Scratch, acx)
        })
        .unwrap_or_else(|e| fail(&format!("could not start the Session: {e}")));
    // The tab opens once the start snapshot (git, off the UI thread) is done.
    wait_for(cx, "the Scratch tab", |cx| {
        area.read_with(cx, |a, _| {
            let l = a.layout();
            l.terminal_ids()
                .iter()
                .filter_map(|t| l.tab(*t))
                .any(|tab| a.tab_label(tab).starts_with("Scratch"))
        })
    })
    .await;
    let ws = Workspace::open(ws_root).unwrap_or_else(|e| fail(&e.to_string()));
    let mut index = Index::open(&ws, &env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    wait_for(cx, "the Session to end", |_| {
        let _ = index.sync_sessions(&env.dirs, &settings.external_prefixes);
        index
            .session(id.as_str())
            .is_ok_and(|s| s.state == SessionState::Ended && s.exit_code.is_some())
    })
    .await;
    // The tab title follows the binding (Scratch became UX-12), picked up by the app's poll.
    wait_for(cx, "the tab title to follow the binding", |cx| {
        area.read_with(cx, |a, _| {
            let l = a.layout();
            l.terminal_ids()
                .iter()
                .filter_map(|t| l.tab(*t))
                .any(|tab| a.tab_label(tab).starts_with("UX-12"))
        })
    })
    .await;
    let s = index
        .session(id.as_str())
        .unwrap_or_else(|e| fail(&e.to_string()));
    let ok_binding = matches!(
        &s.binding,
        Binding::External { id, url } if id == "UX-12" && url == "https://linear.app/acme/issue/UX-12"
    );
    if !ok_binding || s.events != 4 || s.prompts != 1 || s.exit_code != Some(0) {
        fail(&format!("unexpected Session record: {s:?}"));
    }
    println!(
        "smoke: Session {} ended, bound to {} ({} events)",
        s.id,
        s.binding.label(),
        s.events
    );
    // The stub the Scratch Session made when it bound to UX-12 (url from the template).
    let stub = ws_root.join("external").join("UX-12.md");
    let text = fs::read_to_string(&stub).unwrap_or_else(|e| fail(&format!("no UX-12 stub: {e}")));
    if !text.contains("id: UX-12") || !text.contains("url: 'https://linear.app/acme/issue/UX-12'") {
        fail(&format!("unexpected stub: {text}"));
    }
    println!("smoke: External ticket stub external/UX-12.md created on binding");
    area.update(cx, |a, acx| a.close_all(acx));
}
