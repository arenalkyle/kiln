//! A Ticket's repository and the "agent-ready" switch in Ticket detail.

use kiln_core::ticket::{
    AGENT_READY_LABEL, create_ticket, edit_ticket, is_agent_ready, revoke_agent_ready,
};

use super::Harness;

#[test]
fn agent_ready_and_repo_set_in_the_app_count_and_a_label_from_a_file_does_not() {
    let mut h = Harness::sized("ticket-repo", 900.0);
    let ws = h.open_workspace();
    h.enable_tickets();
    let sidebar = h
        .view
        .read_with(&h.cx, |v, _| v.sidebar().cloned())
        .expect("sidebar");
    h.wait_for("the sidebar to load", |h| {
        sidebar.read_with(&h.cx, |s, _| s.loaded())
    });
    h.cx.update(|cx| {
        sidebar.update(cx, |s, cx| s.quick_create("Limit sign-ins", false, cx));
    });
    h.wait_for("the Ticket", |h| {
        sidebar.read_with(&h.cx, |s, _| s.groups().todo.len() == 1 && !s.saving())
    });
    let id = sidebar.read_with(&h.cx, |s, _| s.groups().todo[0].id.clone());
    h.cx.update(|cx| sidebar.update(cx, |s, cx| s.open_detail(&id, cx)));
    let path = ws.tickets_dir().join(format!("{id}.md"));

    // The label written straight into the file allows nothing.
    edit_ticket(&ws, &path, |t| {
        t.labels.push(AGENT_READY_LABEL.to_owned());
        Ok(())
    })
    .expect("edit");
    h.cx.update(|cx| sidebar.update(cx, |s, cx| s.refresh(cx)));
    h.wait_for("the label to show", |h| {
        sidebar.read_with(&h.cx, |s, _| {
            s.detail_ticket().is_some_and(|t| !t.labels.is_empty())
        })
    });
    assert!(!sidebar.read_with(&h.cx, |s, _| s.agent_ready()));

    for on in [true, false, true] {
        h.cx.update(|cx| sidebar.update(cx, |s, cx| s.set_agent_ready(on, cx)));
        h.wait_for("the switch", |h| {
            sidebar.read_with(&h.cx, |s, _| s.agent_ready() == on && !s.saving())
        });
        let ticket = sidebar
            .read_with(&h.cx, |s, _| s.detail_ticket().cloned())
            .expect("detail");
        assert_eq!(is_agent_ready(&h.dirs, &ws, &ticket), on);
    }

    h.cx.update(|cx| sidebar.update(cx, |s, cx| s.set_repo(Some("web".to_owned()), cx)));
    h.wait_for("the repository", |h| {
        sidebar.read_with(&h.cx, |s, _| {
            s.repo().is_some_and(|(r, _)| r == "web") && !s.saving()
        })
    });
    // The yes was for no repository: naming one takes it back.
    assert!(!sidebar.read_with(&h.cx, |s, _| s.agent_ready()));
    h.cx.update(|cx| sidebar.update(cx, |s, cx| s.set_agent_ready(true, cx)));
    h.wait_for("the switch for this repository", |h| {
        sidebar.read_with(&h.cx, |s, _| s.agent_ready() && !s.saving())
    });
    let text = std::fs::read_to_string(&path).expect("file");
    assert!(text.contains("repo: web"), "{text}");

    let parent = sidebar
        .read_with(&h.cx, |s, _| s.detail_ticket().cloned())
        .expect("detail");
    let child = create_ticket(&ws, "Below", Some(&parent.id)).expect("child");
    h.cx.update(|cx| sidebar.update(cx, |s, cx| s.refresh(cx)));
    let child_id = child.id.to_string();
    h.wait_for("the sub-Ticket", |h| {
        let open = sidebar.read_with(&h.cx, |s, _| {
            s.detail_ticket().is_some_and(|t| t.id == child.id)
        });
        if !open {
            h.cx.update(|cx| sidebar.update(cx, |s, cx| s.open_detail(&child_id, cx)));
        }
        sidebar.read_with(&h.cx, |s, _| s.agent_ready())
    });
    let allowed_by = sidebar.read_with(&h.cx, |s, _| s.allowed_by_line());
    assert_eq!(allowed_by, Some(format!("Allowed by {}", parent.id)));
    for on in [false, true] {
        h.cx.update(|cx| sidebar.update(cx, |s, cx| s.set_agent_ready(on, cx)));
        h.wait_for("the switch of the sub-Ticket", |h| {
            sidebar.read_with(&h.cx, |s, _| s.agent_ready() == on && !s.saving())
        });
        assert_eq!(is_agent_ready(&h.dirs, &ws, &child), on);
        assert!(is_agent_ready(&h.dirs, &ws, &parent));
    }
    revoke_agent_ready(&h.dirs, &ws, &parent.id.to_string()).expect("revoked");
    assert!(
        !is_agent_ready(&h.dirs, &ws, &child),
        "back under the parent"
    );
}
