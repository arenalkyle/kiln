use super::*;

/// The `review` scenario: a Ticket in a fresh repository, then [`diff_panel_step`], which goes on
/// to review and accept.
pub(super) async fn diff_and_review(
    cx: &mut AsyncWindowContext,
    view: &Entity<AppView>,
    area: &Entity<TerminalArea>,
    env: &SmokeEnv,
    ws_root: &Path,
) {
    let Some(repo) = git::scratch_repo(env) else {
        return;
    };
    let ws = Workspace::open(ws_root).unwrap_or_else(|e| fail(&e.to_string()));
    let ticket =
        create_ticket(&ws, "Smoke git ticket", None).unwrap_or_else(|e| fail(&e.to_string()));
    let mut settings = Settings::load_from(&env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    settings.worktrees_dir = env
        .root
        .join("smoke-worktrees")
        .to_string_lossy()
        .into_owned();
    area.update(cx, |a, _| a.set_cwd(repo));
    let mut index = Index::open(&ws, &env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    let tid = ticket.id.to_string();
    diff_panel_step(cx, view, area, env, &mut index, &settings, &tid).await;
    area.update(cx, |a, _| a.set_cwd(ws_root.to_path_buf()));
}

/// Step 11, diff panel and file activity (7.2): a Ticket Session whose fake agent reads a.txt,
/// edits b.txt, writes a new c.txt and searches. After it ends the panel's activity shows all
/// four, the diff list shows the edit and the new file, a diff tab for b.txt holds one hunk with
/// the edit, and a saved layout with that tab reloads it.
pub(super) async fn diff_panel_step(
    cx: &mut AsyncWindowContext,
    view: &Entity<AppView>,
    area: &Entity<TerminalArea>,
    env: &SmokeEnv,
    index: &mut Index,
    settings: &Settings,
    tid: &str,
) {
    use crate::diff_panel::{PanelTab, Sel, Subject};
    use crate::diff_view::ViewState;
    use kiln_core::activity::ActivityKind;
    use kiln_core::git::patch::LineKind;
    use kiln_core::layout::DiffTarget;

    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&e.to_string()));
    let mut settings = settings.clone();
    settings.agent_command = format!("\"{}\" --smoke-agent --smoke-tools", exe.display());
    let id = area
        .update(cx, |a, acx| {
            a.start_session_with(MAIN_WINDOW, &settings, Binding::Ticket(tid.to_owned()), acx)
        })
        .unwrap_or_else(|e| fail(&format!("could not start the tools Session: {e}")));
    let id = id.as_str().to_owned();
    wait_for(cx, "the tools Session's end snapshot", |_| {
        let _ = index.sync_sessions(&env.dirs, &settings.external_prefixes);
        index
            .snapshots(&id)
            .is_ok_and(|rows| rows.iter().filter(|r| r.is_ok()).count() == 2)
    })
    .await;

    // Open the panel on the Ticket and select that Session.
    view.update(cx, |v, vcx| v.set_diff_panel_collapsed(false, vcx));
    let panel = view
        .read_with(cx, |v, _| v.diff_panel().cloned())
        .unwrap_or_else(|| fail("diff panel missing"));
    let (sid, ticket) = (id.clone(), tid.to_owned());
    panel.update(cx, |p, pcx| {
        p.pin(Subject::Ticket(ticket), Some(sid), pcx);
        p.set_tab(PanelTab::Files, pcx);
    });
    wait_for(cx, "the panel to list the Session", |cx| {
        panel.read_with(cx, |p, _| {
            p.overview().sessions.iter().any(|r| r.record.id == id)
        })
    })
    .await;
    panel.update(cx, |p, pcx| p.select(Sel::Session(id.clone()), pcx));
    wait_for(cx, "the panel's activity", |cx| {
        panel.read_with(cx, |p, _| {
            p.selected() == Some(&Sel::Session(id.clone()))
                && !p.is_loading()
                && !p.activity().is_empty()
        })
    })
    .await;
    let got: Vec<(ActivityKind, String)> = panel.read_with(cx, |p, _| {
        p.activity()
            .iter()
            .map(|e| {
                let what = e
                    .path
                    .clone()
                    .or_else(|| e.detail.clone())
                    .unwrap_or_default();
                (e.kind, what)
            })
            .collect()
    });
    let want = [
        (ActivityKind::Read, "a.txt"),
        (ActivityKind::Edited, "b.txt"),
        (ActivityKind::Created, "c.txt"),
        (ActivityKind::Searched, "needle"),
    ];
    if got.len() != want.len() || got.iter().zip(want).any(|(g, w)| g.0 != w.0 || g.1 != w.1) {
        fail(&format!("unexpected file activity: {got:?}"));
    }
    let (line, touched) = panel.read_with(cx, |p, _| {
        (
            p.session_lines().into_iter().find(|l| l.id == id),
            p.file_activity().len(),
        )
    });
    if line.map(|l| l.files) != Some("2 files".to_owned()) || touched != 3 {
        fail(&format!(
            "unexpected panel summary: {touched} files touched"
        ));
    }
    println!(
        "smoke: activity view-model shows Read a.txt, Edited b.txt, Created c.txt, Searched: {got:?}"
    );
    let changed: Vec<String> = panel.update(cx, |p, pcx| {
        p.set_tab(PanelTab::Diff, pcx);
        p.rows()
            .iter()
            .filter_map(|r| match r {
                crate::diff_panel::ListRow::Change { change, .. } => Some(change.path.clone()),
                _ => None,
            })
            .collect()
    });
    if changed != ["b.txt", "c.txt"] {
        fail(&format!("unexpected diff list in the panel: {changed:?}"));
    }

    // A diff tab for b.txt: one hunk with the edit.
    if !panel.update(cx, |p, pcx| p.open_diff("b.txt", pcx)) {
        fail("the panel would not open b.txt's diff");
    }
    let target = DiffTarget::session(id.clone(), "b.txt");
    let find_view = |cx: &mut AsyncWindowContext| {
        area.read_with(cx, |a, _| {
            a.windows().terminal_ids().into_iter().find_map(|t| {
                let v = a.diff_view(t)?;
                (a.windows().tab(t)?.spec.diff.as_ref() == Some(&target)).then(|| v.clone())
            })
        })
    };
    let ready = |cx: &mut AsyncWindowContext| {
        find_view(cx)
            .is_some_and(|v| v.read_with(cx, |v, _| matches!(v.state(), ViewState::Ready(_))))
    };
    wait_for(cx, "the diff tab to load", |cx| ready(cx)).await;
    let dv = find_view(cx).unwrap_or_else(|| fail("diff tab missing"));
    let (hunks, added): (usize, Vec<String>) = dv.read_with(cx, |v, _| {
        let p = v.patch_model();
        (
            p.map_or(0, |p| p.hunks.len()),
            p.map(|p| {
                p.hunks
                    .iter()
                    .flat_map(|h| &h.lines)
                    .filter(|l| l.kind == LineKind::Added)
                    .map(|l| l.text.clone())
                    .collect()
            })
            .unwrap_or_default(),
        )
    });
    if hunks != 1 || added != ["edited by tool"] {
        fail(&format!(
            "unexpected patch for b.txt: {hunks} hunk(s), added {added:?}"
        ));
    }
    println!("smoke: diff tab for b.txt has 1 hunk with the edit");

    // The layout with the diff tab reloads it.
    area.update(cx, |a, acx| a.save_layout("smoke-diff", acx));
    area.update(cx, |a, acx| a.close_all(acx));
    if find_view(cx).is_some() {
        fail("the diff tab survived close_all");
    }
    area.update(cx, |a, acx| a.load_layout("smoke-diff", acx));
    wait_for(cx, "the reloaded diff tab", |cx| ready(cx)).await;
    println!("smoke: a saved layout reloads the diff tab");
    review_step(cx, area, &panel, env, index, &settings, &id).await;
    accept_step(
        cx,
        area,
        &panel,
        env,
        index.workspace().root(),
        &settings,
        &id,
    )
    .await;
    view.update(cx, |v, vcx| v.set_diff_panel_collapsed(true, vcx));
    area.update(cx, |a, acx| a.close_all(acx));
}

/// Step 11b, review (9.1): the fake reviewer in both CLIs' output formats answers for the tools
/// Session's diff. Codex format: two finding Decision cards (accept / dismiss) and the run listed
/// under the Session, its output openable as a tab. Copilot format: the same findings, no
/// duplicate cards. Then invalid output: one Info card.
pub(super) async fn review_step(
    cx: &mut AsyncWindowContext,
    area: &Entity<TerminalArea>,
    panel: &Entity<crate::diff_panel::DiffPanel>,
    env: &SmokeEnv,
    index: &mut Index,
    settings: &Settings,
    session: &str,
) {
    use crate::diff_panel::Sel;
    use kiln_core::ReviewerCli;
    use kiln_core::cards::CardKind;
    use kiln_core::review::cards::is_finding;

    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&e.to_string()));
    let ws = index.workspace().clone();
    let cards = || {
        CardStore::new(env.dirs.cards_file())
            .load()
            .unwrap_or_else(|e| fail(&e.to_string()))
            .cards
    };
    let configure = |cx: &mut AsyncWindowContext, reviewer: ReviewerCli, extra: &str| {
        let mut s = settings.clone();
        s.reviewer_cli = reviewer;
        s.review_timeout_secs = 60;
        s.reviewer_command = Some(format!(
            "\"{}\" --smoke-reviewer {} {extra}",
            exe.display(),
            reviewer.as_str()
        ));
        let ws = ws.clone();
        area.update(cx, |a, _| a.set_context(ws, s));
    };

    // Not configured: the button is blocked with a hint.
    area.update(cx, |a, _| a.set_context(ws.clone(), settings.clone()));
    let blocked = panel.read_with(cx, |p, app| p.review_blocked(app));
    if !blocked.is_some_and(|b| b.contains("Reviewer CLI")) {
        fail("Review is not disabled while no reviewer is chosen");
    }

    // Codex format, with an output file.
    let out_file = env.root.join("review-last-message.txt");
    configure(
        cx,
        ReviewerCli::Codex,
        &format!("canned=two out=\"{}\"", out_file.display()),
    );
    let sid = session.to_owned();
    panel.update(cx, |p, pcx| {
        p.select(Sel::Session(sid), pcx);
        p.start_review(pcx);
    });
    if !panel.read_with(cx, |p, _| p.reviewing()) {
        fail("Review did not start");
    }
    if panel
        .read_with(cx, |p, app| p.review_blocked(app))
        .is_none()
    {
        fail("a second review can start while one runs");
    }
    wait_for(cx, "the review's finding cards", |_| {
        cards().iter().filter(|c| is_finding(c)).count() == 2
    })
    .await;
    let found: Vec<_> = cards().into_iter().filter(is_finding).collect();
    let titles: Vec<&str> = found.iter().map(|c| c.title.as_str()).collect();
    let options_ok = found.iter().all(|c| {
        c.kind == CardKind::Decision
            && c.options.iter().map(|o| o.key.as_str()).collect::<Vec<_>>() == ["accept", "dismiss"]
            && c.session.as_ref().map(|s| s.as_str()) == Some(session)
    });
    if titles
        != [
            "[high] Unchecked index can panic",
            "[low] Result of write is ignored",
        ]
        || !options_ok
    {
        fail(&format!("unexpected finding cards: {titles:?}"));
    }
    if !out_file.is_file() {
        fail("the fake Codex did not write its output file");
    }
    wait_for(cx, "the review run in the panel", |cx| {
        panel.read_with(cx, |p, app| {
            !p.reviewing() && p.review_lines(app).iter().any(|l| l.status == "2 findings")
        })
    })
    .await;
    println!("smoke: review (codex format) raised {titles:?}");

    // "Show reviewer output" opens the background terminal as a tab.
    let terminal = panel
        .read_with(cx, |p, app| p.review_lines(app))
        .into_iter()
        .find_map(|l| l.terminal)
        .unwrap_or_else(|| fail("the review run lost its terminal"));
    panel.update(cx, |p, pcx| p.show_review_output(terminal, pcx));
    let shown = area.read_with(cx, |a, _| {
        a.windows()
            .terminal_ids()
            .into_iter()
            .any(|t| t.0 == terminal)
    });
    if !shown {
        fail("Show reviewer output did not open a tab");
    }
    println!("smoke: the reviewer's output opens as a tab");

    // Copilot format: the same findings are not raised twice.
    configure(cx, ReviewerCli::Copilot, "canned=two");
    panel.update(cx, |p, pcx| {
        p.select(Sel::Session(session.to_owned()), pcx);
        p.start_review(pcx);
    });
    wait_for(cx, "the copilot-format review", |cx| {
        // The panel follows focus, which the reviewer's output tab took; read the log instead.
        let done = kiln_core::review::ReviewStore::new(env.dirs.reviews_file())
            .load()
            .unwrap_or_default()
            .iter()
            .filter(|r| r.finished.as_ref().is_some_and(|f| f.findings == 2))
            .count();
        done == 2 && !panel.read_with(cx, |p, _| p.reviewing())
    })
    .await;
    if cards().iter().filter(|c| is_finding(c)).count() != 2 {
        fail("a repeated review raised duplicate finding cards");
    }
    println!("smoke: review (copilot format) found the same 2, no duplicate cards");

    // Invalid output: one Info card.
    configure(cx, ReviewerCli::Codex, "canned=invalid");
    panel.update(cx, |p, pcx| {
        p.select(Sel::Session(session.to_owned()), pcx);
        p.start_review(pcx);
    });
    wait_for(cx, "the invalid-output card", |_| {
        cards()
            .iter()
            .any(|c| c.kind == CardKind::Info && c.title == "Review produced no valid findings")
    })
    .await;
    wait_for(cx, "the panel to settle", |cx| {
        panel.read_with(cx, |p, _| !p.reviewing())
    })
    .await;
    println!("smoke: invalid reviewer output raised an Info card");
    area.update(cx, |a, _| a.set_context(ws.clone(), settings.clone()));
}

/// Step 11c, accept and dismiss (9.2). First on the review's real finding cards for the ended tools
/// Session: dismissing sends nothing and a repeated review does not bring the finding back;
/// accepting queues a delivery that stays pending ("the Session has ended") until it is cancelled.
/// Then on a live fake agent in a real terminal: accepting at a permission prompt writes nothing
/// and shows why, the answer lets it through once, two accepts go out as one paste, a double
/// accept queues once, and an ended Session is never written to.
pub(super) async fn accept_step(
    cx: &mut AsyncWindowContext,
    area: &Entity<TerminalArea>,
    panel: &Entity<crate::diff_panel::DiffPanel>,
    env: &SmokeEnv,
    ws_root: &Path,
    settings: &Settings,
    tools_session: &str,
) {
    use kiln_core::cards::Card;
    use kiln_core::review::cards::is_finding;
    use kiln_core::review::deliver::DeliveryStore;

    let store = CardStore::new(env.dirs.cards_file());
    let deliveries = || {
        DeliveryStore::for_dirs(&env.dirs)
            .load()
            .unwrap_or_else(|e| fail(&e.to_string()))
    };
    let open_findings = || -> Vec<Card> {
        store
            .load()
            .unwrap_or_else(|e| fail(&e.to_string()))
            .cards
            .into_iter()
            .filter(|c| c.is_open() && is_finding(c))
            .collect()
    };
    let label = |cx: &mut AsyncWindowContext, id: &str| {
        area.read_with(cx, |a, _| a.delivery_view(id).map(|d| d.label))
    };

    // Dismiss one real finding, accept the other (its Session ended).
    let found = open_findings();
    let find = |part: &str| {
        found
            .iter()
            .find(|c| c.title.contains(part))
            .cloned()
            .unwrap_or_else(|| fail(&format!("no finding card with {part:?}")))
    };
    let (accepted, dismissed) = (find("Unchecked index"), find("Result of write"));
    if found
        .iter()
        .any(|c| c.session.as_ref().map(|s| s.as_str()) != Some(tools_session))
    {
        fail("a finding card is not about the tools Session");
    }
    area.update(cx, |a, acx| {
        a.resolve_card_option(&dismissed.id, "dismiss", acx)
    });
    if !deliveries().is_empty() {
        fail("dismissing queued a delivery");
    }
    area.update(cx, |a, acx| {
        a.resolve_card_option(&accepted.id, "accept", acx)
    });
    area.update(cx, |a, acx| {
        a.resolve_card_option(&accepted.id, "accept", acx)
    });
    if deliveries().len() != 1 {
        fail("a double accept queued twice");
    }
    wait_for(
        cx,
        "the ended Session's delivery to show why it waits",
        |cx| label(cx, &accepted.id).is_some_and(|l| l.contains("Session has ended")),
    )
    .await;
    println!(
        "smoke: accepted finding for an ended Session stays pending (\"the Session has ended\"); dismiss sent nothing"
    );

    // Cancelling gives up the delivery.
    area.update(cx, |a, acx| a.cancel_delivery(&accepted.id, acx));
    if label(cx, &accepted.id).as_deref() != Some("Not sent (cancelled)") {
        fail("cancelling did not show");
    }

    // A repeated review brings back the accepted finding (still there) but not the dismissed one.
    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&e.to_string()));
    let finished = || {
        kiln_core::review::ReviewStore::new(env.dirs.reviews_file())
            .load()
            .unwrap_or_default()
            .iter()
            .filter(|r| r.finished.is_some())
            .count()
    };
    let before = finished();
    let mut rs = settings.clone();
    rs.reviewer_cli = kiln_core::ReviewerCli::Codex;
    rs.review_timeout_secs = 60;
    rs.reviewer_command = Some(format!(
        "\"{}\" --smoke-reviewer codex canned=two",
        exe.display()
    ));
    let ws0 = Workspace::open(ws_root).unwrap_or_else(|e| fail(&e.to_string()));
    area.update(cx, |a, _| a.set_context(ws0.clone(), rs));
    let sel = tools_session.to_owned();
    panel.update(cx, |p, pcx| {
        p.select(crate::diff_panel::Sel::Session(sel), pcx);
        p.start_review(pcx);
    });
    wait_for(cx, "the repeated review", |cx| {
        finished() > before && !panel.read_with(cx, |p, _| p.reviewing())
    })
    .await;
    let again: Vec<String> = open_findings().into_iter().map(|c| c.title).collect();
    if again != ["[high] Unchecked index can panic"] {
        fail(&format!("repeated review raised {again:?}"));
    }
    for c in open_findings() {
        area.update(cx, |a, acx| a.resolve_card_option(&c.id, "dismiss", acx));
    }
    println!("smoke: a repeated review did not bring back the dismissed finding");

    // A live agent.
    let dir = env.root.join("smoke-echo");
    fs::create_dir_all(&dir).unwrap_or_else(|e| fail(&e.to_string()));
    let received = || fs::read_to_string(dir.join("received.txt")).unwrap_or_default();
    let mut fake = settings.clone();
    fake.agent_command = format!(
        "\"{}\" --smoke-agent --smoke-echo \"{}\"",
        exe.display(),
        dir.display()
    );
    let ws = Workspace::open(ws_root).unwrap_or_else(|e| fail(&e.to_string()));
    area.update(cx, |a, _| a.set_context(ws.clone(), fake.clone()));
    let session = area
        .update(cx, |a, acx| {
            a.start_session_with(MAIN_WINDOW, &fake, Binding::Scratch, acx)
        })
        .unwrap_or_else(|e| fail(&format!("could not start the echo Session: {e}")));
    let key = workspace_key_of(&ws);
    let run = kiln_core::review::Started {
        id: "smoke-echo-review".into(),
        reviewer: "codex".into(),
        prompt_version: "v1".into(),
        scope: kiln_core::review::Scope::Session,
        ticket: None,
        session: Some(session.to_string()),
        workspace: key.clone(),
        repo: ws_root.to_string_lossy().into_owned(),
        from: "a".into(),
        to: "b".into(),
        files: 1,
        omitted: 0,
        pid: std::process::id(),
        terminal: None,
        dir: String::new(),
        at: kiln_core::time::OffsetDateTime::now_utc(),
    };
    let finding = |title: &str| -> String {
        let f = kiln_core::review::schema::Finding {
            id: title.into(),
            severity: kiln_core::review::schema::Severity::High,
            file: "a.rs".into(),
            line: Some(1),
            title: title.into(),
            // An escape sequence in the model's text must not reach the terminal.
            detail: format!("{title} detail\u{1b}[31m"),
            suggestion: None,
        };
        let c = kiln_core::review::cards::finding_card(&run, &f);
        store
            .append_created(&c)
            .unwrap_or_else(|e| fail(&e.to_string()));
        c.id
    };
    let (ca, cb, cc, cd) = (
        finding("Echo A"),
        finding("Echo B"),
        finding("Echo C"),
        finding("Echo D"),
    );
    let sid = session.to_string();
    wait_for(cx, "the echo agent to be running and idle", |cx| {
        area.read_with(cx, |a, _| {
            a.sessions()
                .iter()
                .any(|s| s.id == sid && s.state == SessionState::Running)
        })
    })
    .await;

    // At a permission prompt nothing is typed.
    fs::write(dir.join("prompt"), "").unwrap_or_else(|e| fail(&e.to_string()));
    wait_for(cx, "the agent's permission prompt", |cx| {
        area.read_with(cx, |a, _| {
            a.ticker_items()
                .first()
                .is_some_and(|i| i.text.contains("needs your permission"))
        })
    })
    .await;
    area.update(cx, |a, acx| a.resolve_card_option(&ca, "accept", acx));
    wait_for(cx, "the permission-prompt reason", |cx| {
        label(cx, &ca).is_some_and(|l| l.contains("permission prompt"))
    })
    .await;
    // Two more polls with the prompt open: still nothing typed.
    polls_without_sending(cx, area, env, &[&ca]).await;
    if !received().is_empty() {
        fail(&format!(
            "text was typed at a permission prompt: {:?}",
            received()
        ));
    }
    if area.read_with(cx, |a, _| {
        a.delivery_view(&ca).is_some_and(|v| v.can_send_now)
    }) {
        fail("Send now is offered at a permission prompt");
    }
    println!("smoke: an accepted finding is not typed at a permission prompt and says why");

    // The prompt is answered: delivered once, as the agent's input.
    fs::write(dir.join("proceed"), "").unwrap_or_else(|e| fail(&e.to_string()));
    wait_for(cx, "the delivery after the prompt", |cx| {
        label(cx, &ca).as_deref() == Some("Sent to the agent")
    })
    .await;
    wait_for(cx, "the agent to receive the finding", |_| {
        received().contains("Echo A")
    })
    .await;
    polls_without_sending(cx, area, env, &[]).await;
    let got = received();
    if got.matches("- Echo A").count() != 1 || got.contains("[31m") {
        fail(&format!("unexpected input: {got:?}"));
    }
    println!("smoke: the finding reached the agent's terminal once, after the prompt");

    // Two accepts together are one paste; a double click queues once.
    wait_for(cx, "the agent to be idle again", |cx| {
        area.read_with(cx, |a, _| {
            a.ticker_items().iter().all(|i| !i.text.contains("needs"))
        })
    })
    .await;
    // The user has typed a draft in the terminal: accepted findings wait for it.
    let terminal = area
        .read_with(cx, |a, _| {
            a.sessions()
                .iter()
                .find(|s| s.id == sid)
                .and_then(|s| s.terminal)
        })
        .unwrap_or_else(|| fail("the echo Session has no terminal"));
    area.read_with(cx, |a, _| {
        a.service()
            .get(kiln_core::terminal::TerminalId(terminal))
            .map(|h| h.note_text_input(5))
    })
    .unwrap_or_else(|| fail("the echo terminal is gone"));
    for id in [&cb, &cc, &cb] {
        area.update(cx, |a, acx| a.resolve_card_option(id, "accept", acx));
    }
    wait_for(cx, "the draft reason", |cx| {
        label(cx, &cb).is_some_and(|l| l.contains("unsent text"))
    })
    .await;
    polls_without_sending(cx, area, env, &[&cb, &cc]).await;
    let held = received();
    if held.contains("Echo B") || held.contains("Echo C") {
        fail(&format!("text was typed over the user's draft: {held:?}"));
    }
    if !area.read_with(cx, |a, _| {
        a.delivery_view(&cb)
            .is_some_and(|v| v.can_send_now && v.send_label == "Send after my text")
    }) {
        fail("no \"Send after my text\" for a draft");
    }
    println!("smoke: a draft in the terminal holds accepted findings back");
    area.update(cx, |a, acx| a.send_delivery_now(&cb, acx));
    if deliveries().iter().filter(|x| x.id == cb).count() != 1 {
        fail("double accept queued twice");
    }
    wait_for(cx, "both findings to be sent", |cx| {
        label(cx, &cb).as_deref() == Some("Sent to the agent")
            && label(cx, &cc).as_deref() == Some("Sent to the agent")
    })
    .await;
    wait_for(cx, "the agent to receive both", |_| {
        let r = received();
        r.contains("Echo B") && r.contains("Echo C")
    })
    .await;
    let got = received();
    let (ib, ic) = (got.find("- Echo B"), got.find("- Echo C"));
    if got.matches("- Echo B").count() != 1 || got.matches("- Echo C").count() != 1 || ib >= ic {
        fail(&format!("findings interleaved or repeated: {got:?}"));
    }
    println!("smoke: two accepted findings arrived together, in order, once each");

    // The Session ends: a later accept is never written.
    fs::write(dir.join("quit"), "").unwrap_or_else(|e| fail(&e.to_string()));
    wait_for(cx, "the echo Session to end", |cx| {
        area.read_with(cx, |a, _| {
            a.sessions()
                .iter()
                .any(|s| s.id == sid && s.state == SessionState::Ended)
        })
    })
    .await;
    let before = received();
    area.update(cx, |a, acx| a.resolve_card_option(&cd, "accept", acx));
    wait_for(cx, "the ended-Session reason", |cx| {
        label(cx, &cd).is_some_and(|l| l.contains("ended") || l.contains("closed"))
    })
    .await;
    polls_without_sending(cx, area, env, &[&cd]).await;
    if received() != before {
        fail("text was written to an ended Session");
    }
    area.update(cx, |a, acx| a.cancel_delivery(&cd, acx));
    println!("smoke: accept after the Session ended wrote nothing");
    area.update(cx, |a, _| a.set_context(ws.clone(), settings.clone()));
}

/// Two polls with every timed delivery wait long over: the deliveries in `held` must still be
/// pending. Then a moment for the fake agent to record anything that was written all the same.
pub(super) async fn polls_without_sending(
    cx: &mut AsyncWindowContext,
    area: &Entity<TerminalArea>,
    env: &SmokeEnv,
    held: &[&String],
) {
    for _ in 0..2 {
        wait_for(cx, "a poll with the delivery clock ahead", |cx| {
            area.update(cx, |a, acx| {
                a.smoke_poll_ahead(kiln_core::time::Duration::minutes(5), acx)
            })
        })
        .await;
        let all = kiln_core::review::deliver::DeliveryStore::for_dirs(&env.dirs)
            .load()
            .unwrap_or_else(|e| fail(&e.to_string()));
        for id in held {
            if !all.iter().any(|d| d.id == **id && d.is_pending()) {
                fail(&format!("delivery {id} is no longer pending"));
            }
        }
    }
    cx.background_executor().timer(Duration::from_secs(1)).await;
}
