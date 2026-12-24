use super::*;

/// The text of every line of `text` as a sorted list, for a multiset comparison.
pub(super) fn sorted_lines(text: &str) -> Vec<&str> {
    let mut v: Vec<&str> = text.lines().collect();
    v.sort_unstable();
    v
}

/// Lines in `a` that are not in `b` (multiset difference).
pub(super) fn lines_only_in<'a>(a: &'a str, b: &str) -> Vec<&'a str> {
    let mut rest = sorted_lines(b);
    let mut out = Vec::new();
    for line in sorted_lines(a) {
        match rest.binary_search(&line) {
            Ok(i) => {
                rest.remove(i);
            }
            Err(_) => out.push(line),
        }
    }
    out
}

/// Step 6.1, ticket sidebar: grouping, quick-create, detail edits that touch only their own
/// lines, external edit refresh, and the running-Session dot.
///
/// At `let path = ws.tickets_dir().join(format!("{}.md", …`: An unknown frontmatter key that must
/// survive the edits below.
///
/// At `view.update(cx, |v, cx| v.toggle_sidebar(cx));`: The toggle persists to ui.json (and back).
///
/// At `let id = blocker.id.to_string();`: Detail: comment and state change touch only their own
/// lines.
///
/// At `let renamed = "Smoke blocker renamed";`: An external edit refreshes the open detail.
pub(super) async fn tickets_sidebar(
    cx: &mut AsyncWindowContext,
    view: &Entity<AppView>,
    env: &SmokeEnv,
    ws_root: &Path,
) {
    let ws = Workspace::open(ws_root).unwrap_or_else(|e| fail(&e.to_string()));
    let fail_e = |e: kiln_core::Error| -> ! { fail(&e.to_string()) };
    let blocked = create_ticket(&ws, "Smoke blocked", None).unwrap_or_else(|e| fail_e(e));
    let blocker = create_ticket_with(&ws, "Smoke blocker", None, |t| {
        t.blocks.push(blocked.id.clone());
        t.set_body("Some body text\n");
    })
    .unwrap_or_else(|e| fail_e(e));
    create_ticket_with(&ws, "Smoke finished", None, |t| {
        t.state = State::Done;
        t.closed = Some(now_utc());
        t.close_reason = Some("done in smoke".into());
    })
    .unwrap_or_else(|e| fail_e(e));
    let path = ws.tickets_dir().join(format!("{}.md", blocker.id));
    let text = fs::read_to_string(&path).unwrap_or_else(|e| fail(&e.to_string()));
    let close = text
        .find("\n---\n")
        .unwrap_or_else(|| fail("no frontmatter end"));
    let with_key = format!("{}\nx_custom: keep{}", &text[..close], &text[close..]);
    fs::write(&path, &with_key).unwrap_or_else(|e| fail(&e.to_string()));

    view.update(cx, |v, cx| v.toggle_sidebar(cx));
    if !view.read_with(cx, |v, _| v.sidebar_collapsed())
        || !kiln_core::ui_state::SidebarState::load(&env.dirs).collapsed
    {
        fail("collapsing the sidebar was not remembered");
    }
    view.update(cx, |v, cx| v.toggle_sidebar(cx));
    if kiln_core::ui_state::SidebarState::load(&env.dirs).collapsed {
        fail("re-opening the sidebar was not remembered");
    }
    let sb = view
        .read_with(cx, |v, _| v.sidebar().cloned())
        .unwrap_or_else(|| fail("ticket sidebar missing"));
    wait_for(cx, "sidebar paint", |_| has_painted("sidebar")).await;
    wait_for(cx, "sidebar groups (Todo 2, Done 1)", |cx| {
        sb.read_with(cx, |s, _| {
            let g = s.groups();
            s.loaded() && g.todo.len() == 2 && g.done.len() == 1
        })
    })
    .await;
    let (ready, blocked_by) = sb.read_with(cx, |s, _| {
        (
            s.groups().todo[0].id.clone(),
            s.groups().todo[1].blocked_by.clone(),
        )
    });
    if ready != blocker.id.to_string() || blocked_by != [blocker.id.to_string()] {
        fail(&format!(
            "unexpected groups: ready {ready}, blocked by {blocked_by:?}"
        ));
    }
    println!("smoke: sidebar groups Todo 2 (1 blocked by {ready}), Done 1");

    let before = sb.read_with(cx, |s, _| s.selected().map(str::to_owned));
    sb.update(cx, |s, cx| {
        s.quick_create("Fix login #auth !high", false, cx)
    });
    wait_for(cx, "the new ticket to be selected", |cx| {
        sb.read_with(cx, |s, _| s.selected().map(str::to_owned) != before)
    })
    .await;
    let fixed = sb
        .read_with(cx, |s, _| s.selected().map(str::to_owned))
        .unwrap_or_else(|| fail("the new ticket was not selected"));
    let t =
        Ticket::read(&ws.tickets_dir().join(format!("{fixed}.md"))).unwrap_or_else(|e| fail_e(e));
    if t.title != "Fix login" || t.labels != ["auth"] || t.priority != Some(Priority::High) {
        fail(&format!(
            "quick-create wrote {:?} {:?} {:?}",
            t.title, t.labels, t.priority
        ));
    }
    wait_for(cx, "the quick-created row", |cx| {
        sb.read_with(cx, |s, _| s.groups().todo.iter().any(|r| r.id == fixed))
    })
    .await;
    sb.update(cx, |s, cx| s.quick_create("Child task", true, cx));
    wait_for(cx, "the child to be selected", |cx| {
        sb.read_with(cx, |s, _| s.selected() != Some(fixed.as_str()))
    })
    .await;
    let child = sb
        .read_with(cx, |s, _| s.selected().map(str::to_owned))
        .unwrap_or_else(|| fail("the child was not selected"));
    if child != format!("{fixed}.1") {
        fail(&format!("expected child {fixed}.1, got {child}"));
    }
    wait_for(cx, "the child row indented under its parent", |cx| {
        sb.read_with(cx, |s, _| {
            s.groups()
                .todo
                .iter()
                .any(|r| r.id == child && r.depth == 1)
        })
    })
    .await;
    println!("smoke: quick-create wrote {fixed} (label auth, high) and child {child}");

    let id = blocker.id.to_string();
    sb.update(cx, |s, cx| s.open_detail(&id, cx));
    wait_for(cx, "the detail view", |cx| {
        sb.read_with(cx, |s, _| s.detail_id().as_deref() == Some(id.as_str()))
    })
    .await;
    let original = fs::read_to_string(&path).unwrap_or_else(|e| fail(&e.to_string()));
    sb.update(cx, |s, cx| s.add_comment("smoke comment", cx));
    sb.update(cx, |s, cx| s.set_state(State::InProgress, None, cx));
    wait_for(cx, "the comment and the state to be saved", |cx| {
        sb.read_with(cx, |s, _| !s.saving())
    })
    .await;
    let after = fs::read_to_string(&path).unwrap_or_else(|e| fail(&e.to_string()));
    let removed = lines_only_in(&original, &after);
    let added = lines_only_in(&after, &original);
    let removed_ok = removed
        .iter()
        .all(|l| l.starts_with("state:") || l.starts_with("updated:"));
    let added_ok = added.iter().all(|l| {
        l.starts_with("state: In Progress")
            || l.starts_with("updated:")
            || *l == "## Comments"
            || l.trim().is_empty()
            || (l.starts_with("- ") && l.ends_with(" user: smoke comment"))
    });
    if !removed_ok
        || !added_ok
        || !after.contains("x_custom: keep")
        || !after.contains("Some body text")
    {
        fail(&format!(
            "detail edit changed more than its fields: -{removed:?} +{added:?}"
        ));
    }
    println!("smoke: detail edits changed only state, updated and the comment");

    let renamed = "Smoke blocker renamed";
    edit_ticket(&ws, &path, |t| {
        t.title = renamed.to_owned();
        Ok(())
    })
    .unwrap_or_else(|e| fail_e(e));
    wait_for(cx, "the detail to follow an external edit", |cx| {
        sb.read_with(cx, |s, _| {
            s.detail_ticket().is_some_and(|t| t.title == renamed)
        })
    })
    .await;
    println!("smoke: an external edit refreshed the open detail");

    let area = view
        .read_with(cx, |v, _| v.terminals().cloned())
        .unwrap_or_else(|| fail("terminal area missing"));
    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&e.to_string()));
    let real = Settings::load_from(&env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    let mut fake = real.clone();
    fake.agent_command = format!("\"{}\" --smoke-agent --smoke-hold", exe.display());
    area.update(cx, |a, _| a.set_context(ws.clone(), fake));
    sb.update(cx, |s, cx| s.start_session(cx));
    if let Some(e) = sb.read_with(cx, |s, _| s.detail_error().map(str::to_owned)) {
        fail(&e);
    }
    wait_for(cx, "the running-Session dot", |cx| {
        sb.read_with(cx, |s, _| s.row_running(&id))
    })
    .await;
    println!("smoke: running-Session dot shown on {id}");
    area.update(cx, |a, _| a.set_context(ws.clone(), real));
    area.update(cx, |a, acx| a.close_all(acx));
    sb.update(cx, |s, cx| s.close_detail(cx));
}
