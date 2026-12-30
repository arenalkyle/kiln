//! The plan marker above a terminal and the Plan panel it opens (ADR-0033).

use std::path::Path;

use gpui::{Entity, Focusable, point, px};
use kiln_core::layout::Axis;
use kiln_core::session::Binding;
use kiln_core::settings::Settings;
use kiln_core::terminal::TerminalId;
use kiln_core::ticket::create_ticket_with;
use kiln_core::windows::MAIN_WINDOW;
use kiln_core::workspace::Workspace;

use super::Harness;
use super::sessions::{click, fake_claude, hook_beside_this_test};
use crate::panel_sides::Panel;
use crate::plan_model::Section;
use crate::terminal_area::TerminalArea;
use crate::terminal_window::marker;
use crate::tokens::HIT_TARGET;
use crate::ui::painted_bounds;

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

fn has_keyboard(h: &mut Harness, area: &Entity<TerminalArea>, id: TerminalId) -> bool {
    let area = area.clone();
    h.update(|window, cx| {
        area.read(cx)
            .view(id)
            .is_some_and(|v| v.focus_handle(cx).is_focused(window))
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

/// The terminal area, set up to start Sessions of the fake agent in `ws`.
fn sessions_area(h: &mut Harness, ws: &Workspace) -> Entity<TerminalArea> {
    let area = h
        .view
        .read_with(&h.cx, |v, _| v.terminals().cloned())
        .expect("terminal area");
    hook_beside_this_test();
    let fake = fake_claude(h);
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
    area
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
    let area = sessions_area(&mut h, &ws);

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

#[test]
fn pressing_the_marker_focuses_its_pane() {
    let mut h = Harness::sized("plan-marker-focus", 2400.);
    let ws = h.open_workspace();
    h.enable_tickets();
    let ticket = create_ticket_with(&ws, "Big", None, |t| {
        t.set_body("## Acceptance criteria\n\n- [ ] a\n");
    })
    .expect("ticket");
    let area = sessions_area(&mut h, &ws);
    let terminal = start(&mut h, &area, Binding::Ticket(ticket.id.to_string()));
    let focus = |h: &Harness| area.read_with(&h.cx, |a, _| a.layout().focus());
    let first = focus(&h);
    let left = area
        .read_with(&h.cx, |a, _| a.active_terminal(MAIN_WINDOW))
        .expect("a tab");
    h.cx.update(|cx| area.update(cx, |a, cx| a.split(MAIN_WINDOW, Axis::Row, cx)));
    h.wait_for("the second pane", |h| focus(h) != first);
    let right = area
        .read_with(&h.cx, |a, _| a.active_terminal(MAIN_WINDOW))
        .expect("a tab");
    h.wait_for("the keyboard", |h| has_keyboard(h, &area, right));
    marker::BOUNDS.with(|b| b.borrow_mut().clear());
    h.update(|window, _| window.refresh());
    h.settle();
    h.wait_for("the marker", |_| marker_of(terminal).is_some());

    click(&mut h, marker_of(terminal).expect("marker").1);
    h.wait_for("the panel", |h| open(h));
    assert_eq!(focus(&h), first);
    h.wait_for("the keyboard in the pane", |h| has_keyboard(h, &area, left));
    assert!(!has_keyboard(&mut h, &area, right));
}

/// Waits until the file at `path` reads `expected` and the box has been drawn again.
fn wait_file(h: &mut Harness, path: &Path, expected: &str) {
    h.wait_for("the file", |_| {
        std::fs::read_to_string(path).is_ok_and(|text| text == expected)
    });
    h.update(|window, _| window.refresh());
    h.settle();
}

#[test]
fn a_click_in_the_panel_ticks_and_unticks_the_file() {
    let mut h = Harness::new("plan-tick");
    let ws = h.open_workspace();
    h.enable_tickets();
    let ticket = create_ticket_with(&ws, "Big", None, |t| {
        t.set_body("## Acceptance criteria\n\n- [ ] a\n");
    })
    .expect("ticket");
    let path = ws.tickets_dir().join(format!("{}.md", ticket.id));
    let before = std::fs::read_to_string(&path).expect("the file");
    let after = before.replace("[ ] a", "[x] a");
    let area = sessions_area(&mut h, &ws);
    let terminal = start(&mut h, &area, Binding::Ticket(ticket.id.to_string()));
    h.wait_for("the marker", |_| marker_of(terminal).is_some());
    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.set_plan_open(true, window, cx)));
    let ticked = |h: &Harness| listed(h).is_some_and(|s| s[0].criteria[0].ticked);

    for (expected, on) in [(&after, true), (&before, false)] {
        h.wait_for("the box", |_| painted_bounds("plan-criterion").is_some());
        // The panel is revealed by a mask on the real clock, and a masked box takes no click.
        std::thread::sleep(crate::tokens::motion::NORMAL * 2);
        h.update(|window, _| window.refresh());
        h.settle();
        let row = painted_bounds("plan-criterion").expect("a box");
        assert!(row.size.height >= HIT_TARGET);
        // Its very edge: the whole height is the checkbox's, not only the box.
        click(&mut h, point(row.left() + px(6.), row.bottom() - px(1.)));
        wait_file(&mut h, &path, expected);
        h.wait_for("the panel to show it", |h| ticked(h) == on);
    }
}

#[test]
fn a_click_in_the_ticket_view_ticks_and_the_file_is_read_again() {
    let mut h = Harness::new("plan-tick-detail");
    let ws = h.open_workspace();
    h.enable_tickets();
    let ticket = create_ticket_with(&ws, "Big", None, |t| {
        t.set_body(
            "## Acceptance criteria\n\n- [x] a\n- [ ] b\n- [ ] c\n\n\
             ## Notes\n\n- [ ] d\n- [ ] e\n",
        );
    })
    .expect("ticket");
    let id = ticket.id.to_string();
    let path = ws.tickets_dir().join(format!("{id}.md"));
    let before = std::fs::read_to_string(&path).expect("the file");
    let area = sessions_area(&mut h, &ws);
    let terminal = start(&mut h, &area, Binding::Ticket(id.clone()));
    h.wait_for("1 of 3", |_| {
        marker_of(terminal).is_some_and(|m| m.0 == "1 of 3")
    });
    let sidebar = h
        .view
        .read_with(&h.cx, |v, _| v.sidebar().cloned())
        .expect("sidebar");
    h.wait_for("the Ticket", |h| {
        sidebar.read_with(&h.cx, |s, _| s.loaded() && !s.groups().todo.is_empty())
    });
    h.cx.update(|cx| sidebar.update(cx, |s, cx| s.open_detail(&id, cx)));
    let boxes = |h: &Harness| sidebar.read_with(&h.cx, |s, _| s.detail_boxes());

    // Ticked on disk: the marker and the open Ticket read it again.
    let second = before.replace("[ ] b", "[x] b");
    std::fs::write(&path, &second).expect("write");
    h.wait_for("2 of 3", |_| {
        marker_of(terminal).is_some_and(|m| m.0 == "2 of 3")
    });
    h.wait_for("the Ticket view", |h| {
        boxes(h) == [true, true, false, false, false]
    });

    // The last criterion is the last box that takes a click; those under Notes do not.
    let third = second.replace("[ ] c", "[x] c");
    for (expected, text) in [(&third, "3 of 3"), (&second, "2 of 3")] {
        h.update(|window, _| window.refresh());
        h.settle();
        h.wait_for("the box", |_| painted_bounds("criterion-box").is_some());
        let at = painted_bounds("criterion-box").expect("a box").center();
        click(&mut h, at);
        wait_file(&mut h, &path, expected);
        h.wait_for("the marker", |_| {
            marker_of(terminal).is_some_and(|m| m.0 == text)
        });
        h.wait_for("the write", |h| {
            sidebar.read_with(&h.cx, |s, _| !s.saving())
        });
    }
}
