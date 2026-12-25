use super::*;

/// Step 11, result cards (8.1): a Ticket with result cards on gets an Info card when its Session
/// ends (next to a Decision drift card), the panel lists Decisions first and condenses the Info
/// body, resolving the Decision works from the panel, and attaching the result appends a section
/// to the Working Doc without touching the bytes before it.
///
/// At `let sidebar = view`: The toggle in the Ticket detail writes the preference file (on by
/// default).
///
/// At `wait_for(cx, "the result and drift cards in the …`: The poll raises the Info card and the
/// drift Decision card; the app list picks them up.
///
/// At `let result_id = area.read_with(cx, |a, _|`: By ID: the title names the Session by its
/// terminal's number while that is open.
///
/// At `panel.update(cx, |p, cx|`: "Show full" expands in place; filters and the Ticket filter
/// narrow the list.
///
/// At `panel.update(cx, |p, cx|`: Resolve the Decision card through the panel, then attach the
/// result from the Info card.
pub(super) async fn result_cards(
    cx: &mut AsyncWindowContext,
    view: &Entity<AppView>,
    area: &Entity<TerminalArea>,
    env: &SmokeEnv,
    ws_root: &Path,
) {
    use crate::cards_model::CardFilter;
    use crate::cards_panel::CardCmd;
    use kiln_core::cards::CardKind;
    use kiln_core::result::is_result;

    let repo = env.root.join("smoke-result-repo");
    fs::create_dir_all(&repo).unwrap_or_else(|e| fail(&e.to_string()));
    fs::write(repo.join("tracked.txt"), "one\n").unwrap_or_else(|e| fail(&e.to_string()));
    let in_git = git::git_ok(&repo, &["init", "-q"])
        && git::git_ok(&repo, &["add", "-A"])
        && git::git_ok(&repo, &["commit", "-q", "-m", "init"]);
    let ws = Workspace::open(ws_root).unwrap_or_else(|e| fail(&e.to_string()));
    let key = workspace_key_of(&ws);
    let ticket = create_ticket(&ws, "Smoke result", None).unwrap_or_else(|e| fail(&e.to_string()));
    let other = create_ticket(&ws, "Smoke other", None).unwrap_or_else(|e| fail(&e.to_string()));
    let tid = ticket.id.to_string();
    let doc = ws.tickets_dir().join(&tid).join("doc.md");
    fs::create_dir_all(doc.parent().unwrap_or(ws_root)).unwrap_or_else(|e| fail(&e.to_string()));
    let original = "# Smoke result\r\n\r\nmy own notes, no final newline";
    fs::write(&doc, original).unwrap_or_else(|e| fail(&e.to_string()));
    let sidebar = view
        .read_with(cx, |v, _| v.sidebar().cloned())
        .unwrap_or_else(|| fail("the sidebar is missing"));
    wait_for(cx, "the Ticket detail", |cx| {
        sidebar.update(cx, |s, scx| s.open_detail(&tid, scx));
        sidebar.read_with(cx, |s, _| s.detail_id().as_deref() == Some(tid.as_str()))
    })
    .await;
    if !sidebar.read_with(cx, |s, _| s.result_cards()) {
        fail("result cards must be on by default");
    }
    for on in [false, true] {
        sidebar.update(cx, |s, scx| s.set_result_cards(on, scx));
        wait_for(cx, "the Result cards toggle to be saved", |cx| {
            sidebar.read_with(cx, |s, _| !s.saving())
        })
        .await;
        if kiln_core::ticket_prefs::TicketPrefs::load(&env.dirs).result_cards(&ws, &tid) != on {
            fail("the Result cards toggle was not saved");
        }
    }

    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&e.to_string()));
    let mut settings = Settings::load_from(&env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    settings.agent_command = format!(
        "\"{}\" --smoke-agent --smoke-edit --smoke-result",
        exe.display()
    );
    area.update(cx, |a, _| a.set_cwd(repo.clone()));
    let id = area
        .update(cx, |a, acx| {
            a.start_session_with(MAIN_WINDOW, &settings, Binding::Ticket(tid.clone()), acx)
        })
        .unwrap_or_else(|e| fail(&format!("could not start the result Session: {e}")));
    let id = id.as_str().to_owned();
    settings.agent_command = format!(
        "\"{}\" --smoke-agent {} --smoke-stay {} \"{}\"",
        exe.display(),
        other.id,
        std::process::id(),
        env.root.join("smoke-result-agent.done").display()
    );
    area.update(cx, |a, _| a.set_cwd(ws_root.to_path_buf()));
    let live = area
        .update(cx, |a, acx| {
            a.start_session_with(MAIN_WINDOW, &settings, Binding::Ticket(tid.clone()), acx)
        })
        .unwrap_or_else(|e| fail(&format!("could not start the drift Session: {e}")));
    let live = live.as_str().to_owned();

    wait_for(cx, "the result and drift cards in the app", |cx| {
        area.read_with(cx, |a, _| {
            let of = |id: &str| {
                a.cards()
                    .iter()
                    .filter(|c| {
                        c.workspace == key && c.session.as_ref().is_some_and(|s| s.as_str() == id)
                    })
                    .collect::<Vec<_>>()
            };
            of(&id).into_iter().any(is_result)
                && of(&live).iter().any(|c| c.kind == CardKind::Decision)
        })
    })
    .await;
    let panel = view
        .read_with(cx, |v, cx| {
            v.main_window().map(|w| w.read(cx).cards_panel().clone())
        })
        .unwrap_or_else(|| fail("the cards panel is missing"));
    area.update(cx, |a, acx| a.set_cards_open(true, acx));
    wait_for(cx, "the cards panel paint", |_| has_painted("cards-panel")).await;

    let views = |cx: &mut AsyncWindowContext| panel.read_with(cx, |p, cx| p.views(cx));
    let listed = views(cx);
    let kinds: Vec<CardKind> = listed.iter().map(|v| v.kind).collect();
    let first_info = kinds.iter().position(|k| *k == CardKind::Info);
    let last_decision = kinds.iter().rposition(|k| *k == CardKind::Decision);
    if first_info.zip(last_decision).is_none_or(|(i, d)| d > i) {
        fail(&format!("Decisions must come before Info cards: {kinds:?}"));
    }
    let result_id = area.read_with(cx, |a, _| {
        a.cards()
            .iter()
            .find(|c| is_result(c) && c.session.as_ref().is_some_and(|s| s.as_str() == id))
            .map(|c| c.id.clone())
    });
    let info = listed
        .iter()
        .find(|v| Some(&v.id) == result_id.as_ref())
        .cloned()
        .unwrap_or_else(|| fail("the panel does not list the result card"));
    let decision = listed
        .iter()
        .find(|v| v.kind == CardKind::Decision && v.title.contains(&other.id.to_string()))
        .cloned()
        .unwrap_or_else(|| fail("the panel does not list the drift card"));
    let keys: Vec<&str> = decision.options.iter().map(|o| o.key.as_str()).collect();
    if keys != ["rebind", "keep", "discovered"] {
        fail(&format!("drift card options: {keys:?}"));
    }
    let option_keys: Vec<&str> = info.options.iter().map(|o| o.key.as_str()).collect();
    if option_keys != ["attach", "dismiss"] || !info.expandable || info.expanded {
        fail(&format!("result card view: {info:?}"));
    }
    if info.body.text.contains("Fifth.") || !info.body.text.starts_with("Smoke final message.") {
        fail(&format!(
            "the Info body is not condensed: {:?}",
            info.body.text
        ));
    }
    let facts = info.facts.clone().unwrap_or_default();
    let want = if in_git {
        "2 files changed"
    } else {
        "changes unknown"
    };
    if !facts.contains(want) {
        fail(&format!("facts line {facts:?} lacks {want:?}"));
    }
    panel.update(cx, |p, cx| {
        p.handle(CardCmd::ToggleExpand(info.id.clone()), cx)
    });
    let expanded = views(cx);
    let full = expanded
        .iter()
        .find(|v| v.id == info.id)
        .map(|v| v.body.text.clone());
    if !full.is_some_and(|t| t.contains("Fifth.")) {
        fail("Show full did not expand the Info card");
    }
    panel.update(cx, |p, cx| {
        p.handle(CardCmd::ToggleExpand(info.id.clone()), cx);
        p.set_filter(CardFilter::Info, cx);
    });
    if views(cx).iter().any(|v| v.kind != CardKind::Info) {
        fail("the Info filter lists other cards");
    }
    panel.update(cx, |p, cx| p.set_filter(CardFilter::Decisions, cx));
    if views(cx).iter().any(|v| v.kind != CardKind::Decision) {
        fail("the Decisions filter lists other cards");
    }
    panel.update(cx, |p, cx| {
        p.set_filter(CardFilter::All, cx);
        p.set_ticket_only(true, cx);
    });
    area.update(cx, |a, acx| {
        a.set_detail_ticket(Some(other.id.to_string()), acx)
    });
    if views(cx).iter().any(|v| v.id == info.id) {
        fail("the Ticket filter still lists another Ticket's card");
    }
    area.update(cx, |a, acx| a.set_detail_ticket(Some(tid.clone()), acx));
    if !views(cx).iter().any(|v| v.id == info.id) {
        fail("the Ticket filter hides the open Ticket's card");
    }
    area.update(cx, |a, acx| a.set_detail_ticket(None, acx));
    panel.update(cx, |p, cx| p.set_ticket_only(false, cx));
    println!(
        "smoke: result Info card and drift Decision card listed (Decisions first, condensed, filters work)"
    );

    panel.update(cx, |p, cx| {
        p.handle(
            CardCmd::Option {
                id: decision.id.clone(),
                key: "keep".into(),
            },
            cx,
        );
    });
    wait_for(cx, "the drift card to be resolved", |cx| {
        area.read_with(cx, |a, _| !a.saving_cards())
    })
    .await;
    let store = CardStore::new(env.dirs.cards_file());
    let resolved = |cid: &str| {
        store
            .load()
            .ok()
            .and_then(|l| l.cards.into_iter().find(|c| c.id == cid))
            .and_then(|c| c.resolved.map(|r| r.option_key))
    };
    if resolved(&decision.id).as_deref() != Some("keep")
        || views(cx).iter().any(|v| v.id == decision.id)
    {
        fail("resolving the drift card from the panel did not work");
    }
    panel.update(cx, |p, cx| {
        p.handle(
            CardCmd::Option {
                id: info.id.clone(),
                key: "attach".into(),
            },
            cx,
        );
    });
    wait_for(cx, "the result to be attached", |cx| {
        area.read_with(cx, |a, _| !a.saving_cards())
    })
    .await;
    if resolved(&info.id).as_deref() != Some("attach") {
        fail("the result card was not resolved with attach");
    }
    let after = fs::read(&doc).unwrap_or_else(|e| fail(&e.to_string()));
    let text = String::from_utf8_lossy(&after).into_owned();
    if !after.starts_with(original.as_bytes())
        || !text[original.len()..].starts_with("\r\n\r\n## Result: Session ")
        || !text.contains("Smoke final message.")
        || !text.contains("Fifth.")
        || !text.contains(want)
    {
        fail(&format!("attached Working Doc: {text:?}"));
    }
    panel.update(cx, |p, cx| p.set_show_resolved(true, cx));
    if !views(cx)
        .iter()
        .any(|v| v.id == info.id && v.resolved.is_some())
    {
        fail("Show resolved does not list the resolved card");
    }
    println!(
        "smoke: drift card resolved from the panel; result attached to doc.md, original bytes intact"
    );
    area.update(cx, |a, acx| a.set_cards_open(false, acx));
    area.update(cx, |a, acx| a.close_all(acx));
    script_card(cx, area, &panel, env, &ws).await;
}

/// Step 11.2: a long multi-line command in an ended Session's log raises a Script card; the
/// panel draws the whole of it before offering to save, and saving writes that text.
///
/// At `let lines = format!`: One write, so no sync sees the Session half logged.
async fn script_card(
    cx: &mut AsyncWindowContext,
    area: &Entity<TerminalArea>,
    panel: &Entity<crate::cards_panel::CardsPanel>,
    env: &SmokeEnv,
    ws: &Workspace,
) {
    use crate::cards_model::ScriptView;
    use crate::cards_panel::CardCmd;
    use kiln_core::events::{KilnEvent, append_line, format_ts, kiln_line};
    use kiln_core::session::SessionId;
    use kiln_core::time::OffsetDateTime;

    let command = format!(
        "cargo build --workspace &&\n  cargo nextest run {}\n# end",
        "--no-capture ".repeat(30)
    );
    let id = SessionId::generate();
    let log = env.dirs.events_dir().join(format!("{id}.jsonl"));
    let now = OffsetDateTime::now_utc();
    let started = KilnEvent::SessionStarted {
        binding: Binding::Scratch,
        workspace: workspace_key_of(ws),
        cwd: env.root.to_string_lossy().into_owned(),
        agent: "claude".into(),
        branch: None,
        pid: None,
        resumed_from: None,
    };
    let ran = serde_json::json!({"v": 1, "ts": format_ts(now), "session": id.as_str(),
        "payload": {"hook_event_name": "PostToolUse", "tool_name": "Bash",
        "tool_input": {"command": command}}});
    let ended = KilnEvent::SessionEnded {
        reason: "exit".into(),
    };
    let lines = format!(
        "{}{ran}\n{}",
        kiln_line(id.as_str(), now, &started),
        kiln_line(id.as_str(), now, &ended)
    );
    append_line(&log, &lines).unwrap_or_else(|e| fail(&e.to_string()));
    let mine = |c: &&kiln_core::cards::Card| {
        kiln_core::scripts::card::is_script(c)
            && c.session
                .as_ref()
                .is_some_and(|s| s.as_str() == id.as_str())
    };
    wait_for(cx, "the Script card", |cx| {
        area.read_with(cx, |a, _| a.cards().iter().any(|c| mine(&c)))
    })
    .await;
    area.update(cx, |a, acx| a.set_cards_open(true, acx));
    let view = |cx: &mut AsyncWindowContext| {
        let card = area.read_with(cx, |a, _| a.cards().iter().find(mine).map(|c| c.id.clone()));
        panel.read_with(cx, |p, cx| {
            p.views(cx)
                .into_iter()
                .find(|v| Some(&v.id) == card.as_ref())
        })
    };
    wait_for(cx, "the whole command on the Script card", |cx| {
        view(cx).is_some_and(
            |v| matches!(&v.script, Some(ScriptView::Ready(s)) if s[0].text == command),
        )
    })
    .await;
    let shown = view(cx).unwrap_or_else(|| fail("the Script card is gone"));
    panel.update(cx, |p, cx| {
        p.handle(
            CardCmd::Option {
                id: shown.id.clone(),
                key: "save".into(),
            },
            cx,
        );
    });
    wait_for(cx, "the Script to be saved", |cx| {
        area.read_with(cx, |a, _| !a.saving_cards())
    })
    .await;
    let saved = fs::read_to_string(ws.root().join("scripts").join("cargo-build.md"))
        .unwrap_or_else(|e| fail(&format!("the Script was not saved: {e}")));
    if !saved.contains(&command) {
        fail(&format!(
            "the Script differs from what was shown: {saved:?}"
        ));
    }
    if !kiln_core::scripts::skill::skill_path(ws).is_file() {
        fail("the kiln-scripts skill was not written");
    }
    println!("smoke: Script card showed the whole command; saved to scripts/ and listed");
    area.update(cx, |a, acx| a.set_cards_open(false, acx));
}
