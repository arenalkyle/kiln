use super::*;

/// The `review` scenario: a Ticket in a fresh repository, then [`diff_panel_step`], which goes on
/// to review and accept.
///
/// At `let branched = git::git_ok(&repo, &["checkout", …`: A branch with one commit, so the sidebar
/// has a commit list.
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
    let settings = Settings::load_from(&env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    let branched = git::git_ok(&repo, &["checkout", "-q", "-b", "smoke-work"])
        && fs::write(repo.join("committed.txt"), "on the branch\n").is_ok()
        && git::git_ok(&repo, &["add", "-A"])
        && git::git_ok(&repo, &["commit", "-q", "-m", "branch work"]);
    if !branched {
        fail("could not prepare the branch of the smoke repository");
    }
    area.update(cx, |a, _| a.set_cwd(repo));
    let mut index = Index::open(&ws, &env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    let tid = ticket.id.to_string();
    diff_panel_step(cx, view, area, env, &mut index, &settings, &tid).await;
    area.update(cx, |a, _| a.set_cwd(ws_root.to_path_buf()));
}

/// Step 11, diff sidebar (17.2): a Ticket Session whose fake agent edits b.txt and writes a new
/// c.txt in a repository. The sidebar lists that repository with both files, the branch's commit
/// can be selected, unfolding b.txt shows the edit in place and "open as tab" opens a diff tab
/// that is remembered.
///
/// At `if !panel.update(cx, |p, pcx| p.open_tab(&root, …`: Open as a tab: the same change.
pub(super) async fn diff_panel_step(
    cx: &mut AsyncWindowContext,
    view: &Entity<AppView>,
    area: &Entity<TerminalArea>,
    env: &SmokeEnv,
    index: &mut Index,
    settings: &Settings,
    tid: &str,
) {
    use crate::diff_view::ViewState;
    use kiln_core::git::patch::{FilePatch, LineKind};
    use kiln_core::repos::Selection;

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

    view.update(cx, |v, vcx| v.set_diff_panel_collapsed(false, vcx));
    let panel = view
        .read_with(cx, |v, _| v.diff_panel().cloned())
        .unwrap_or_else(|| fail("diff sidebar missing"));
    let listed = |cx: &mut AsyncWindowContext| -> Vec<(String, Option<u64>, Option<u64>)> {
        panel.read_with(cx, |p, _| {
            p.repos()
                .iter()
                .filter(|r| r.root.ends_with("smoke-repo"))
                .flat_map(|r| &r.files)
                .map(|f| {
                    let c = &f.change;
                    (c.path.clone(), c.added, c.removed)
                })
                .collect()
        })
    };
    let uncommitted = [
        ("b.txt".to_owned(), Some(1), Some(0)),
        ("c.txt".to_owned(), Some(1), Some(0)),
    ];
    // The sidebar opens on All: the committed file too.
    wait_for(cx, "the sidebar to list the repository's changes", |cx| {
        listed(cx).len() == 3
    })
    .await;
    let (root, commits) = panel.read_with(cx, |p, _| {
        let r = p
            .repos()
            .iter()
            .find(|r| r.root.ends_with("smoke-repo"))
            .unwrap_or_else(|| fail("the repository is gone from the sidebar"));
        (r.root.clone(), r.commits.clone())
    });
    let [commit] = commits.as_slice() else {
        fail(&format!("expected one commit on the branch: {commits:?}"));
    };
    println!("smoke: the diff sidebar opens on all three changed files");

    panel.update(cx, |p, pcx| p.click_commit(&root, &commit.id, false, pcx));
    wait_for(cx, "the commit's files", |cx| {
        listed(cx) == [("committed.txt".to_owned(), Some(1), Some(0))]
    })
    .await;
    panel.update(cx, |p, pcx| p.select(&root, Selection::All, pcx));
    wait_for(cx, "all changes", |cx| listed(cx).len() == 3).await;
    panel.update(cx, |p, pcx| p.select(&root, Selection::Uncommitted, pcx));
    wait_for(cx, "the uncommitted files again", |cx| {
        listed(cx) == uncommitted
    })
    .await;
    println!("smoke: single commit, All and Uncommitted select their files");

    let edit = |p: &FilePatch| {
        let added: Vec<&str> = p
            .hunks
            .iter()
            .flat_map(|h| &h.lines)
            .filter(|l| l.kind == LineKind::Added)
            .map(|l| l.text.as_str())
            .collect();
        p.hunks.len() == 1 && added == ["edited by tool"]
    };
    panel.update(cx, |p, pcx| p.toggle_file(&root, "b.txt", pcx));
    wait_for(cx, "b.txt to unfold", |cx| {
        panel.read_with(cx, |p, _| {
            p.is_unfolded()
                && p.repos().iter().any(|r| {
                    r.patches
                        .get("b.txt")
                        .is_some_and(|x| x.as_ref().is_ok_and(edit))
                })
        })
    })
    .await;
    println!("smoke: b.txt unfolds in place with its edit");

    if !panel.update(cx, |p, pcx| p.open_tab(&root, "b.txt", pcx)) {
        fail("the sidebar would not open b.txt in a tab");
    }
    let find_view = |cx: &mut AsyncWindowContext| {
        area.read_with(cx, |a, _| {
            a.windows().terminal_ids().into_iter().find_map(|t| {
                let v = a.diff_view(t)?;
                let spec = a.windows().tab(t)?.spec.diff.as_ref()?;
                (spec.file == "b.txt").then(|| v.clone())
            })
        })
    };
    wait_for(cx, "the diff tab to load", |cx| {
        find_view(cx)
            .is_some_and(|v| v.read_with(cx, |v, _| matches!(v.state(), ViewState::Ready(_))))
    })
    .await;
    let dv = find_view(cx).unwrap_or_else(|| fail("diff tab missing"));
    if !dv.read_with(cx, |v, _| v.patch_model().is_some_and(edit)) {
        fail("unexpected patch in b.txt's diff tab");
    }
    println!("smoke: the diff tab for b.txt has 1 hunk with the edit");
    panel.update(cx, |p, pcx| p.toggle_file(&root, "b.txt", pcx));

    if !load_open_tabs(&env.dirs).iter().any(|t| t.diff.is_some()) {
        fail("the diff tab is not remembered");
    }
    println!("smoke: the diff tab is remembered");
    review_step(cx, area, &panel, env, index, &settings, &id, &root).await;
    accept_step(
        cx,
        area,
        &panel,
        env,
        index.workspace().root(),
        &settings,
        &id,
        &root,
    )
    .await;
    view.update(cx, |v, vcx| v.set_diff_panel_collapsed(true, vcx));
    area.update(cx, |a, acx| a.close_all(acx));
}

/// Step 11b, review (9.1): the fake reviewer in both CLIs' output formats answers for the tools
/// Session's diff. Codex format: two finding Decision cards (accept / dismiss) and the run listed
/// under the Session, its output openable as a tab. Copilot format: the same findings, no
/// duplicate cards. Then invalid output: one Info card.
///
/// At `configure(cx, ReviewerCli::Copilot, "canned=two");`: Copilot format: the same findings are
/// not raised twice.
#[allow(clippy::too_many_arguments)]
pub(super) async fn review_step(
    cx: &mut AsyncWindowContext,
    area: &Entity<TerminalArea>,
    panel: &Entity<crate::diff_sidebar::DiffSidebar>,
    env: &SmokeEnv,
    index: &mut Index,
    settings: &Settings,
    session: &str,
    root: &Path,
) {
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

    area.update(cx, |a, _| a.set_context(ws.clone(), settings.clone()));
    let blocked = panel.read_with(cx, |p, app| p.review_blocked(app));
    if !blocked.is_some_and(|b| b.contains("Reviewer CLI")) {
        fail("Review is offered while no reviewer is chosen");
    }

    let out_file = env.root.join("review-last-message.txt");
    configure(
        cx,
        ReviewerCli::Codex,
        &format!("canned=two out=\"{}\"", out_file.display()),
    );
    panel.update(cx, |p, pcx| p.start_review(root, pcx));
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
    let titles: Vec<&str> = found.iter().filter_map(|c| c.answer.as_deref()).collect();
    let options_ok = found.iter().all(|c| {
        c.kind == CardKind::Decision
            && c.options.iter().map(|o| o.key.as_str()).collect::<Vec<_>>() == ["accept", "dismiss"]
            && c.session.as_ref().map(|s| s.as_str()) == Some(session)
    });
    if titles != ["Unchecked index can panic", "Result of write is ignored"] || !options_ok {
        fail(&format!("unexpected finding cards: {titles:?}"));
    }
    if !out_file.is_file() {
        fail("the fake Codex did not write its output file");
    }
    let run = |p: &crate::diff_sidebar::DiffSidebar| {
        p.repos()
            .iter()
            .find(|r| r.root == root)
            .and_then(|r| r.review.clone())
    };
    wait_for(cx, "the review run in the sidebar", |cx| {
        panel.read_with(cx, |p, _| {
            !p.reviewing() && run(p).is_some_and(|r| r.status == "2 findings")
        })
    })
    .await;
    println!("smoke: review (codex format) raised {titles:?}");

    let terminal = panel
        .read_with(cx, |p, _| run(p).and_then(|r| r.terminal))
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

    configure(cx, ReviewerCli::Copilot, "canned=two");
    panel.update(cx, |p, pcx| p.start_review(root, pcx));
    wait_for(cx, "the copilot-format review", |cx| {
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

    configure(cx, ReviewerCli::Codex, "canned=invalid");
    panel.update(cx, |p, pcx| p.start_review(root, pcx));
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
///
/// At `let found = open_findings();`: Dismiss one real finding, accept the other (its Session
/// ended).
///
/// At `area.update(cx, |a, acx| …`: Cancelling gives up the delivery.
///
/// At `let exe = …`: A repeated review brings back the accepted finding (still there) but not the
/// dismissed one.
///
/// At `detail: format!("{title} detail\u{1b}[31m")`: An escape sequence in the model's text must
/// not reach the terminal.
///
/// At `fs::write(dir.join("prompt"), …`: At a permission prompt nothing is typed.
///
/// At `polls_without_sending(cx, area, env, …`: Two more polls with the prompt open: still nothing
/// typed.
///
/// At `fs::write(dir.join("proceed"), …`: The prompt is answered: delivered once, as the agent's
/// input.
///
/// At `let terminal = area`: The user has typed a draft in the terminal: accepted findings wait for
/// it.
///
/// At `fs::write(dir.join("quit"), …`: The Session ends: a later accept is never written.
#[allow(clippy::too_many_arguments)]
pub(super) async fn accept_step(
    cx: &mut AsyncWindowContext,
    area: &Entity<TerminalArea>,
    panel: &Entity<crate::diff_sidebar::DiffSidebar>,
    env: &SmokeEnv,
    ws_root: &Path,
    settings: &Settings,
    tools_session: &str,
    root: &Path,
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

    let found = open_findings();
    let find = |part: &str| {
        found
            .iter()
            .find(|c| c.answer.as_deref().is_some_and(|a| a.contains(part)))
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
    wait_for(cx, "the card to be resolved", |cx| {
        area.read_with(cx, |a, _| !a.saving_cards())
    })
    .await;
    if !deliveries().is_empty() {
        fail("dismissing queued a delivery");
    }
    area.update(cx, |a, acx| {
        a.resolve_card_option(&accepted.id, "accept", acx)
    });
    area.update(cx, |a, acx| {
        a.resolve_card_option(&accepted.id, "accept", acx)
    });
    wait_for(cx, "the card to be resolved", |cx| {
        area.read_with(cx, |a, _| !a.saving_cards())
    })
    .await;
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

    area.update(cx, |a, acx| a.cancel_delivery(&accepted.id, acx));
    if label(cx, &accepted.id).as_deref() != Some("Not sent (cancelled)") {
        fail("cancelling did not show");
    }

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
    panel.update(cx, |p, pcx| p.start_review(root, pcx));
    wait_for(cx, "the repeated review", |cx| {
        finished() > before && !panel.read_with(cx, |p, _| p.reviewing())
    })
    .await;
    let again: Vec<String> = open_findings()
        .into_iter()
        .filter_map(|c| c.answer)
        .collect();
    if again != ["Unchecked index can panic"] {
        fail(&format!("repeated review raised {again:?}"));
    }
    for c in open_findings() {
        area.update(cx, |a, acx| a.resolve_card_option(&c.id, "dismiss", acx));
    }
    wait_for(cx, "the card to be resolved", |cx| {
        area.read_with(cx, |a, _| !a.saving_cards())
    })
    .await;
    println!("smoke: a repeated review did not bring back the dismissed finding");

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

    fs::write(dir.join("prompt"), "").unwrap_or_else(|e| fail(&e.to_string()));
    wait_for(cx, "the agent's permission prompt", |cx| {
        area.read_with(cx, |a, _| {
            a.needs_you()
                .first()
                .is_some_and(|r| r.message.contains("needs your permission"))
        })
    })
    .await;
    area.update(cx, |a, acx| a.resolve_card_option(&ca, "accept", acx));
    wait_for(cx, "the permission-prompt reason", |cx| {
        label(cx, &ca).is_some_and(|l| l.contains("permission prompt"))
    })
    .await;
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

    wait_for(cx, "the agent to be idle again", |cx| {
        area.read_with(cx, |a, _| {
            !a.needs_you()
                .iter()
                .any(|r| r.message.contains("needs your permission"))
        })
    })
    .await;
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
    wait_for(cx, "the card to be resolved", |cx| {
        area.read_with(cx, |a, _| !a.saving_cards())
    })
    .await;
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
