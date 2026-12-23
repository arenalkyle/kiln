use super::*;
use crate::session_bar::Launch;
use kiln_core::terminal::TerminalId;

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
    session_bar(cx, area, env, ws_root, settings).await;
}

/// The Session bar: numbers are not reused, a Session starts in the focused terminal's folder,
/// and Claude is typed into a shell that stays when the agent exits.
async fn session_bar(
    cx: &mut AsyncWindowContext,
    area: &Entity<TerminalArea>,
    env: &SmokeEnv,
    ws_root: &Path,
    settings: Settings,
) {
    let here = ws_root.join("some folder");
    fs::create_dir_all(&here).unwrap_or_else(|e| fail(&e.to_string()));
    let canon = |p: &Path| fs::canonicalize(p).unwrap_or_else(|e| fail(&e.to_string()));
    // Starts from the bar and returns the new focused terminal and its number.
    async fn start(
        cx: &mut AsyncWindowContext,
        area: &Entity<TerminalArea>,
        launch: Launch,
        folder: Option<PathBuf>,
    ) -> (TerminalId, u32) {
        let count =
            |cx: &mut AsyncWindowContext| area.read_with(cx, |a, _| a.numbers().list().len());
        let before = count(cx);
        area.update(cx, |a, acx| a.start(MAIN_WINDOW, launch, folder, acx));
        wait_for(cx, "the Session from the bar", |cx| count(cx) == before + 1).await;
        area.read_with(cx, |a, _| {
            let t = a.active_terminal(MAIN_WINDOW);
            let t = t.unwrap_or_else(|| fail("no focused terminal"));
            let n = a.numbers().get(t);
            (t, n.unwrap_or_else(|| fail("the terminal has no number")))
        })
    }

    let (first, n1) = start(cx, area, Launch::Shell, Some(here.clone())).await;
    // The same folder without being told: it is where the focused terminal is.
    let (second, n2) = start(cx, area, Launch::Shell, None).await;
    let cwd = area
        .read_with(cx, |a, _| a.terminal(second))
        .and_then(|t| t.spec().cwd.clone())
        .unwrap_or_else(|| fail("the shell has no folder"));
    if n2 != n1 + 1 || canon(&cwd) != canon(&here) {
        fail(&format!(
            "second Session: number {n2} after {n1}, folder {cwd:?}"
        ));
    }
    area.update(cx, |a, acx| a.close_tab(second, acx));
    // Nothing was entered in it, so whatever its startup files still run is not asked about.
    wait_for(cx, "the second shell to close", |cx| {
        area.read_with(cx, |a, _| {
            if let Some(text) = a
                .windows()
                .layout(MAIN_WINDOW)
                .and_then(|l| l.pane_of(second))
                .and_then(|pane| a.close_prompt_text(MAIN_WINDOW, Some(pane)))
            {
                fail(&format!("closing an unused shell asked: {text}"));
            }
            a.terminal(second).is_none()
        })
    })
    .await;
    let (_, n3) = start(cx, area, Launch::Shell, None).await;
    if n3 != n2 + 1 {
        fail(&format!("number {n3} after closing {n2}"));
    }
    // `first` is now a hidden tab; its number brings it back.
    area.update(cx, |a, acx| a.show_numbered(MAIN_WINDOW, first, acx));
    if area.read_with(cx, |a, _| a.active_terminal(MAIN_WINDOW)) != Some(first) {
        fail("the number did not show its terminal");
    }
    println!("smoke: Session bar numbers and start folder");

    let ws = Workspace::open(ws_root).unwrap_or_else(|e| fail(&e.to_string()));
    area.update(cx, |a, _| a.set_context(ws.clone(), settings.clone()));
    let (claude, _) = start(cx, area, Launch::Claude, None).await;
    let mut index = Index::open(&ws, &env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    wait_for(cx, "the typed agent's Session to end", |_| {
        let _ = index.sync_sessions(&env.dirs, &settings.external_prefixes);
        index.sessions().is_ok_and(|all| {
            all.iter().any(|s| {
                s.terminal == Some(claude.0)
                    && s.state == SessionState::Ended
                    && s.events > 0
                    && canon(Path::new(&s.cwd)) == canon(&here)
            })
        })
    })
    .await;
    if !area
        .read_with(cx, |a, _| a.terminal(claude))
        .is_some_and(|t| t.is_alive())
    {
        fail("the shell went away with its agent");
    }
    println!("smoke: agent typed into a shell, which stays after it exits");
    area.update(cx, |a, acx| a.close_all(acx));
}
