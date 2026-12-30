//! The plan marker above a terminal and the Plan panel it opens (ADR-0033).

use gpui::{Entity, point, px};
use kiln_core::session::Binding;
use kiln_core::settings::Settings;
use kiln_core::ticket::create_ticket_with;
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;
use super::sessions::{click, fake_claude, hook_beside_this_test};
use crate::panel_sides::Panel;
use crate::plan_model::Section;
use crate::terminal_area::TerminalArea;
use crate::terminal_window::marker;
use crate::tokens::HIT_TARGET;

fn start(h: &mut Harness, area: &Entity<TerminalArea>, binding: Binding) -> u64 {
    let session =
        h.cx.update(|cx| area.update(cx, |a, cx| a.start_session(MAIN_WINDOW, binding, cx)))
            .expect("a Session")
            .to_string();
    h.wait_for("the Session", |h| {
        area.read_with(&h.cx, |a, _| a.sessions().iter().any(|r| r.id == session))
    });
    area.read_with(&h.cx, |a, _| a.active_terminal(MAIN_WINDOW))
        .expect("a terminal")
        .0
}

fn marker_of(terminal: u64) -> Option<(String, gpui::Point<gpui::Pixels>)> {
    marker::BOUNDS.with(|b| {
        b.borrow()
            .get(&terminal)
            .map(|(text, bounds)| (text.clone(), bounds.center()))
    })
}

fn listed(h: &Harness) -> Option<Vec<Section>> {
    h.view.read_with(&h.cx, |v, cx| {
        v.plan_panel().expect("plan panel").read(cx).listed(cx)
    })
}

fn open(h: &Harness) -> bool {
    h.view
        .read_with(&h.cx, |v, _| v.columns_for_test().contains(Panel::Plan))
}

#[test]
fn the_marker_opens_the_plan_and_closes_it() {
    let mut h = Harness::new("plan-marker");
    let ws = h.open_workspace();
    h.enable_tickets();
    let body = |criteria: &str| format!("## Acceptance criteria\n\n{criteria}\n");
    let parent = create_ticket_with(&ws, "Big", None, |_| {}).expect("parent");
    let first = create_ticket_with(&ws, "First", Some(&parent.id), |t| {
        t.set_body(&body("- [x] a\n- [ ] b"));
    })
    .expect("first");
    create_ticket_with(&ws, "Second", Some(&parent.id), |t| {
        t.set_body(&body("- [ ] c"));
    })
    .expect("second");
    let area = h
        .view
        .read_with(&h.cx, |v, _| v.terminals().cloned())
        .expect("terminal area");
    hook_beside_this_test();
    let fake = fake_claude(&h);
    let settings = Settings {
        agent_command: format!("\"{}\"", fake.display()),
        playwright_mcp_command: String::new(),
        tickets_enabled: true,
        ..Settings::load_from(&h.dirs).expect("settings")
    };
    let cwd = ws.root().to_path_buf();
    h.cx.update(|cx| {
        area.update(cx, |a, _| {
            a.set_context(ws.clone(), settings);
            a.set_cwd(cwd);
        });
    });

    let child = start(&mut h, &area, Binding::Ticket(first.id.to_string()));
    h.wait_for("the marker", |_| marker_of(child).is_some());
    let (text, at) = marker_of(child).expect("marker");
    assert_eq!(text, "Phase 1 of 2 \u{b7} 1 of 2");
    assert!(!open(&h));

    click(&mut h, at);
    h.wait_for("the panel", |h| open(h));
    let sections = listed(&h).expect("a plan");
    let got: Vec<_> = sections
        .iter()
        .map(|s| (s.heading.as_str(), s.current, s.criteria.len()))
        .collect();
    assert_eq!(
        got,
        [
            ("Big", false, 0),
            ("Phase 1: First", true, 2),
            ("Phase 2: Second", false, 1),
        ]
    );
    let target = marker::BOUNDS.with(|b| b.borrow()[&child].1);
    assert!(target.size.height >= HIT_TARGET);
    let under_the_line = point(target.center().x, target.bottom() - px(1.));
    click(&mut h, under_the_line);
    h.wait_for("the panel to close", |h| !open(h));

    let top = start(&mut h, &area, Binding::Ticket(parent.id.to_string()));
    h.wait_for("the parent's marker", |_| marker_of(top).is_some());
    assert_eq!(marker_of(top).expect("marker").0, text);

    marker::BOUNDS.with(|b| b.borrow_mut().clear());
    let scratch = start(&mut h, &area, Binding::Scratch);
    h.update(|window, _| window.refresh());
    h.settle();
    assert!(marker_of(scratch).is_none());
    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.set_plan_open(true, window, cx)));
    h.settle();
    assert_eq!(listed(&h), None);
}
