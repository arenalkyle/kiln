//! The Ghosts panel's Tree view (60.1) and the graph tab (60.2), over Ticket files and a pull
//! request card. Statuses that need a running Session or a Ghost are tested in `core` and
//! `graph_tree.rs`; where the boxes go is tested in `core`.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Entity, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput,
    ScrollDelta, ScrollEvent, point, px,
};
use gpui_component::{Theme, ThemeMode};
use kiln_core::Workspace;
use kiln_core::cards::CardStore;
use kiln_core::graph::layout::BOX_WIDTH;
use kiln_core::pr_card::{self, PrFacts};
use kiln_core::session::workspace_key_of;
use kiln_core::ticket::{State, Ticket, TicketId};
use kiln_core::ui_state::load_open_tabs;
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;
use super::sessions::send;
use crate::graph_view::GraphView;

#[test]
fn the_tree_lists_folds_and_grows() {
    let mut h = Harness::new("graph-tree");
    let ws = h.open_workspace();
    // With Tickets off, a card loses its Ticket.
    h.enable_tickets();
    let id = |s: &str| TicketId::parse(s).expect("a Ticket ID");
    std::fs::create_dir_all(ws.tickets_dir()).expect("tickets folder");
    for (ticket, parent, state, blocks) in [
        ("kiln-1", None, State::NotStarted, None),
        ("kiln-1.1", Some("kiln-1"), State::Done, None),
        ("kiln-1.1.1", Some("kiln-1.1"), State::Done, None),
        (
            "kiln-1.2",
            Some("kiln-1"),
            State::NotStarted,
            Some("kiln-1.3"),
        ),
        ("kiln-1.3", Some("kiln-1"), State::NotStarted, None),
        ("kiln-1.4", Some("kiln-1"), State::InProgress, None),
    ] {
        let mut made = Ticket::new(id(ticket), "Part");
        made.parent = parent.map(id);
        made.state = state;
        made.blocks.extend(blocks.map(id));
        let path = ws.tickets_dir().join(format!("{ticket}.md"));
        std::fs::write(path, made.render().expect("Ticket text")).expect("Ticket file");
    }
    let facts = PrFacts {
        repo: "one".into(),
        number: 7,
        title: "Part".into(),
        base: "main".into(),
        head: "abc".into(),
        ..PrFacts::default()
    };
    let store = CardStore::new(h.dirs.cards_file());
    pr_card::raise(
        &store,
        &workspace_key_of(&ws),
        &facts,
        (None, "kiln-1.4"),
        "",
    )
    .expect("a pull request card");

    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.set_ghosts_open(true, window, cx)));
    h.cx.run_until_parked();
    let panel = view
        .read_with(&h.cx, |v, _| v.ghosts_panel().cloned())
        .expect("the Ghosts panel");
    h.update(|_, cx| panel.update(cx, |p, cx| p.set_tree(true, cx)));
    let tree = panel.read_with(&h.cx, |p, _| p.tree().clone());

    let expected = [
        "kiln-1 0 Not started",
        "kiln-1.1 1 Done",
        "kiln-1.2 1 Not started",
        "kiln-1.3 1 Blocked by kiln-1.2",
        "kiln-1.4 1 Waiting for your review",
    ];
    h.wait_for("the tree", |h| {
        tree.read_with(&h.cx, |t, cx| t.lines(cx)) == expected
    });
    h.screenshot_pending("ghosts-tree");

    h.update(|_, cx| tree.update(cx, |t, cx| t.fold(&id("kiln-1.1"), cx)));
    let lines = tree.read_with(&h.cx, |t, cx| t.lines(cx));
    assert_eq!(lines[2], "kiln-1.1.1 2 Done");
    h.update(|_, cx| tree.update(cx, |t, cx| t.fold(&id("kiln-1"), cx)));
    assert_eq!(
        tree.read_with(&h.cx, |t, cx| t.lines(cx)),
        ["kiln-1 0 Not started"]
    );
    h.update(|_, cx| tree.update(cx, |t, cx| t.fold(&id("kiln-1"), cx)));

    h.update(|_, cx| tree.update(cx, |t, cx| t.toggle(&id("kiln-1.4"), cx)));
    h.cx.run_until_parked();
    assert!(tree.read_with(&h.cx, |t, _| t.is_grown(&id("kiln-1.4"))));
    h.screenshot_pending("ghosts-tree-grown");
    h.finish();
}

/// Writes Tickets as `(ID, parent, state, the Ticket it blocks)`.
fn write_tickets(ws: &Workspace, tickets: &[(String, Option<String>, State, Option<String>)]) {
    std::fs::create_dir_all(ws.tickets_dir()).expect("tickets folder");
    for (ticket, parent, state, blocks) in tickets {
        let id = |s: &String| TicketId::parse(s).expect("a Ticket ID");
        let mut made = Ticket::new(id(ticket), "Part");
        made.parent = parent.as_ref().map(id);
        made.state = *state;
        made.blocks.extend(blocks.as_ref().map(id));
        let path = ws.tickets_dir().join(format!("{ticket}.md"));
        std::fs::write(path, made.render().expect("Ticket text")).expect("Ticket file");
    }
}

#[test]
fn an_unchanged_tree_is_not_rebuilt() {
    let mut h = Harness::new("graph-builds");
    let ws = h.open_workspace();
    h.enable_tickets();
    let ticket = |id: &str, parent: &str| {
        let parent = (!parent.is_empty()).then(|| parent.to_owned());
        (id.to_owned(), parent, State::NotStarted, None)
    };
    write_tickets(&ws, &[ticket("kiln-1", ""), ticket("kiln-1.1", "kiln-1")]);
    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.set_ghosts_open(true, window, cx)));
    h.cx.run_until_parked();
    let panel = view
        .read_with(&h.cx, |v, _| v.ghosts_panel().cloned())
        .expect("the Ghosts panel");
    h.update(|_, cx| panel.update(cx, |p, cx| p.set_tree(true, cx)));
    let tree = panel.read_with(&h.cx, |p, _| p.tree().clone());
    let expected = ["kiln-1 0 Not started", "kiln-1.1 1 Not started"];
    h.wait_for("the tree", |h| {
        tree.read_with(&h.cx, |t, cx| t.lines(cx)) == expected
    });
    h.settle();

    let builds = |h: &Harness| tree.read_with(&h.cx, |t, _| t.builds);
    let before = builds(&h);
    let area = h.area();
    h.cx.update(|cx| area.update(cx, |_, cx| cx.notify()));
    h.settle();
    assert_eq!(builds(&h), before);
    let parent = TicketId::parse("kiln-1").expect("a Ticket ID");
    h.update(|_, cx| tree.update(cx, |t, cx| t.fold(&parent, cx)));
    h.settle();
    assert_eq!(builds(&h), before + 1);
    h.finish();
}

#[test]
fn a_tree_shown_again_folds_what_finished_while_hidden() {
    let mut h = Harness::new("graph-shown-again");
    let ws = h.open_workspace();
    h.enable_tickets();
    let write = |done: bool| {
        let state = if done { State::Done } else { State::NotStarted };
        let ticket = |id: &str, parent: &str, state| {
            let parent = (!parent.is_empty()).then(|| parent.to_owned());
            (id.to_owned(), parent, state, None)
        };
        write_tickets(
            &ws,
            &[
                ticket("kiln-1", "", State::NotStarted),
                ticket("kiln-1.1", "kiln-1", state),
                ticket("kiln-1.1.1", "kiln-1.1", state),
                ticket("kiln-1.2", "kiln-1", State::NotStarted),
            ],
        );
    };
    write(false);
    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.set_ghosts_open(true, window, cx)));
    h.cx.run_until_parked();
    let panel = view
        .read_with(&h.cx, |v, _| v.ghosts_panel().cloned())
        .expect("the Ghosts panel");
    h.update(|_, cx| panel.update(cx, |p, cx| p.set_tree(true, cx)));
    let tree = panel.read_with(&h.cx, |p, _| p.tree().clone());
    let drawn = |h: &Harness| tree.read_with(&h.cx, |t, _| t.drawn_lines());
    h.wait_for("the tree", |h| drawn(h).len() == 4);

    h.update(|_, cx| panel.update(cx, |p, cx| p.set_tree(false, cx)));
    h.settle();
    h.settle();
    h.cx.advance_clock(Duration::from_secs(10));
    h.settle();
    write(true);
    h.update(|_, cx| panel.update(cx, |p, cx| p.set_tree(true, cx)));
    h.wait_for("the new read", |h| {
        drawn(h).iter().any(|l| l == "kiln-1.1 1 Done")
    });
    h.settle();
    assert_eq!(
        drawn(&h),
        [
            "kiln-1 0 Not started",
            "kiln-1.1 1 Done",
            "kiln-1.2 1 Not started"
        ]
    );

    let facts = PrFacts {
        repo: "one".into(),
        number: 7,
        title: "Part".into(),
        base: "main".into(),
        head: "abc".into(),
        ..PrFacts::default()
    };
    pr_card::raise(
        &CardStore::new(h.dirs.cards_file()),
        &workspace_key_of(&ws),
        &facts,
        (None, "kiln-1.2"),
        "",
    )
    .expect("a pull request card");
    h.wait_for("the card in the drawn rows", |h| {
        drawn(h).last().map(String::as_str) == Some("kiln-1.2 1 Waiting for your review")
    });
    h.finish();
}

#[test]
fn a_parent_opens_as_a_graph_tab() {
    let mut h = Harness::new("graph-tab");
    let ws = h.open_workspace();
    h.enable_tickets();
    let ticket = |id: &str, parent: &str, state, blocks: Option<&str>| {
        let parent = (!parent.is_empty()).then(|| parent.to_owned());
        (id.to_owned(), parent, state, blocks.map(str::to_owned))
    };
    use State::{Done, InProgress, NotStarted};
    write_tickets(
        &ws,
        &[
            ticket("kiln-1", "", NotStarted, None),
            ticket("kiln-1.1", "kiln-1", Done, None),
            ticket("kiln-1.2", "kiln-1", NotStarted, Some("kiln-1.3")),
            ticket("kiln-1.3", "kiln-1", NotStarted, None),
            ticket("kiln-1.1.1", "kiln-1.1", Done, None),
            ticket("kiln-1.2.1", "kiln-1.2", InProgress, None),
        ],
    );
    let area = h.area();
    let tab =
        h.cx.update(|cx| area.update(cx, |a, cx| a.open_graph_tab("kiln-1", cx)))
            .expect("a graph tab");
    let again =
        h.cx.update(|cx| area.update(cx, |a, cx| a.open_graph_tab("kiln-1", cx)));
    assert_eq!(again, Some(tab));
    let graph = area
        .read_with(&h.cx, |a, _| a.graph_view(tab).cloned())
        .expect("graph view");
    let expected = [
        "kiln-1 Not started",
        "kiln-1.1 Done",
        "kiln-1.2 Not started",
        "kiln-1.3 Blocked by kiln-1.2",
        "kiln-1.1.1 Done",
        "kiln-1.2.1 Not started",
    ];
    h.wait_for("the graph", |h| {
        h.settle();
        graph.read_with(&h.cx, |g, cx| g.reading_order(cx)) == expected
    });
    assert!(
        load_open_tabs(&h.dirs)
            .iter()
            .any(|t| t.graph.as_deref() == Some("kiln-1")),
        "the tab is remembered"
    );
    h.press("down");
    let focused = |h: &mut Harness| {
        let graph = graph.clone();
        h.update(|window, cx| graph.read(cx).focused_box(window, cx))
    };
    assert_eq!(
        focused(&mut h).as_deref(),
        Some("kiln-1"),
        "a new tab has the keyboard"
    );
    h.screenshot_pending("graph-tab");
    h.update(|window, cx| Theme::change(ThemeMode::Light, Some(window), cx));
    h.screenshot_pending("graph-tab-light");
    h.update(|window, cx| Theme::change(ThemeMode::Dark, Some(window), cx));

    let id = |s: &str| TicketId::parse(s).expect("a Ticket ID");
    let spot = |h: &Harness, s: &str| {
        graph
            .read_with(&h.cx, |g, _| g.spot(&id(s)))
            .expect("a box")
    };
    h.cx.update(|cx| graph.update(cx, |g, cx| g.request_focus(cx)));
    h.settle();
    for (key, at) in [
        ("down", "kiln-1"),
        ("down", "kiln-1.1"),
        ("right", "kiln-1.2"),
    ] {
        h.press(key);
        assert_eq!(focused(&mut h).as_deref(), Some(at), "after {key}");
    }

    let (beside, under) = (spot(&h, "kiln-1.3"), spot(&h, "kiln-1.2.1"));
    h.press("enter");
    super::settings::release(&mut h, "enter");
    h.wait_for("the box to grow", |h| {
        h.cx.advance_clock(Duration::from_secs(1));
        h.settle();
        spot(h, "kiln-1.2").2 > 0.0 && spot(h, "kiln-1.2.1").1 > under.1
    });
    assert!(graph.read_with(&h.cx, |g, cx| g.is_grown(&id("kiln-1.2"), cx)));
    assert_eq!(spot(&h, "kiln-1.2.1").0, under.0, "nothing moves sideways");
    assert_eq!(spot(&h, "kiln-1.3"), beside);
    h.screenshot_pending("graph-tab-grown");
    h.cx.update(|cx| graph.update(cx, |g, cx| g.request_focus(cx)));
    h.settle();

    let zoom = |h: &Harness| graph.read_with(&h.cx, |g, _| g.zoom());
    h.press("-");
    assert!(zoom(&h) < 1.0);
    h.press("+");
    h.press("+");
    assert!(zoom(&h) > 1.0);
    h.press("0");
    assert!(zoom(&h) <= 1.0);
    h.finish();
}

#[test]
fn two_hundred_tickets_are_one_graph() {
    let mut h = Harness::new("graph-many");
    let ws = h.open_workspace();
    h.enable_tickets();
    let tickets: Vec<_> = std::iter::once(("kiln-1".to_owned(), None, State::NotStarted, None))
        .chain((1..200).map(|n| {
            (
                format!("kiln-1.{n}"),
                Some("kiln-1".to_owned()),
                State::NotStarted,
                None,
            )
        }))
        .collect();
    write_tickets(&ws, &tickets);
    let area = h.area();
    let tab =
        h.cx.update(|cx| area.update(cx, |a, cx| a.open_graph_tab("kiln-1", cx)))
            .expect("a graph tab");
    let graph = area
        .read_with(&h.cx, |a, _| a.graph_view(tab).cloned())
        .expect("graph view");
    h.wait_for("all boxes", |h| {
        h.settle();
        graph.read_with(&h.cx, |g, cx| g.reading_order(cx).len()) == 200
    });

    let drawn = |h: &Harness| graph.read_with(&h.cx, |g, _| g.drawn());
    h.wait_for("boxes on screen", |h| {
        h.settle();
        !drawn(h).is_empty()
    });
    let (width, zoom) = graph.read_with(&h.cx, |g, _| (g.view_width(), g.zoom()));
    let in_view = 1 + (width / (BOX_WIDTH * zoom)).ceil() as usize + 1;
    assert!(in_view < 50, "{width}");
    let count = drawn(&h).len();
    assert!(count <= in_view, "{count} of {in_view}");

    h.press("down");
    h.press("down");
    for _ in 0..40 {
        h.press("right");
    }
    h.cx.advance_clock(Duration::from_secs(1));
    h.settle();
    let focused = h
        .update(|window, cx| graph.read(cx).focused_box(window, cx))
        .expect("a box still has the keyboard");
    let after = drawn(&h);
    assert!(after.contains(&focused), "{focused} is drawn");
    let count = after.len();
    assert!(count <= in_view + 3, "{count} of {in_view}");
    h.finish();
}

/// The tree reads its files every few seconds, and draws again only for a change.
#[test]
fn a_read_that_finds_nothing_new_draws_nothing() {
    let mut h = Harness::new("graph-still");
    let ws = h.open_workspace();
    h.enable_tickets();
    write_tickets(&ws, &[("kiln-1".to_owned(), None, State::NotStarted, None)]);
    let area = h.area();
    let tab =
        h.cx.update(|cx| area.update(cx, |a, cx| a.open_graph_tab("kiln-1", cx)))
            .expect("a graph tab");
    let graph = area
        .read_with(&h.cx, |a, _| a.graph_view(tab).cloned())
        .expect("graph view");
    h.wait_for("the box", |h| {
        h.settle();
        graph.read_with(&h.cx, |g, cx| g.reading_order(cx).len()) == 1
    });
    let (of_tree, of_area) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let (trees, areas) = (of_tree.clone(), of_area.clone());
    let tree = graph.read_with(&h.cx, |g, _| g.tree().clone());
    let _subs = h.cx.update(|cx| {
        (
            cx.observe(&tree, move |_, _| trees.set(trees.get() + 1)),
            cx.observe(&area, move |_, _| areas.set(areas.get() + 1)),
        )
    });
    for _ in 0..4 {
        h.cx.advance_clock(Duration::from_secs(4));
        h.settle();
    }
    assert_eq!(of_tree.get(), of_area.get());

    write_tickets(&ws, &[("kiln-1".to_owned(), None, State::Done, None)]);
    h.wait_for("the change", |h| {
        h.cx.advance_clock(Duration::from_secs(4));
        h.settle();
        graph.read_with(&h.cx, |g, cx| g.reading_order(cx)) == ["kiln-1 Done"]
    });
    h.finish();
}

fn open_graph(h: &mut Harness) -> (Workspace, Entity<GraphView>) {
    let ws = h.open_workspace();
    h.enable_tickets();
    let ticket = |id: &str, parent: &str| {
        let parent = (!parent.is_empty()).then(|| parent.to_owned());
        (id.to_owned(), parent, State::NotStarted, None)
    };
    write_tickets(
        &ws,
        &[
            ticket("kiln-1", ""),
            ticket("kiln-1.1", "kiln-1"),
            ticket("kiln-1.2", "kiln-1"),
            ticket("kiln-1.3", "kiln-1"),
            ticket("kiln-1.1.1", "kiln-1.1"),
        ],
    );
    let graph = graph_tab(h, 5);
    (ws, graph)
}

fn graph_tab(h: &mut Harness, boxes: usize) -> Entity<GraphView> {
    let area = h.area();
    let tab =
        h.cx.update(|cx| area.update(cx, |a, cx| a.open_graph_tab("kiln-1", cx)))
            .expect("a graph tab");
    let graph = area
        .read_with(&h.cx, |a, _| a.graph_view(tab).cloned())
        .expect("graph view");
    h.wait_for("the graph", |h| {
        h.settle();
        graph.read_with(&h.cx, |g, cx| g.reading_order(cx).len()) == boxes
    });
    rest(h);
    graph
}

fn rest(h: &mut Harness) {
    for _ in 0..4 {
        h.cx.advance_clock(Duration::from_secs(1));
        h.settle();
    }
}

fn id(s: &str) -> TicketId {
    TicketId::parse(s).expect("a Ticket ID")
}

fn focused_box(h: &mut Harness, graph: &Entity<GraphView>) -> Option<String> {
    let graph = graph.clone();
    h.update(|window, cx| graph.read(cx).focused_box(window, cx))
}

fn spot(h: &Harness, graph: &Entity<GraphView>, ticket: &str) -> (f32, f32, f32) {
    graph
        .read_with(&h.cx, |g, _| g.spot(&id(ticket)))
        .expect("a box")
}

fn grow_second(h: &mut Harness, graph: &Entity<GraphView>) {
    for key in ["down", "down", "right"] {
        h.press(key);
    }
    assert_eq!(focused_box(h, graph).as_deref(), Some("kiln-1.2"));
    h.press("enter");
    super::settings::release(h, "enter");
    rest(h);
    assert!(graph.read_with(&h.cx, |g, cx| g.is_grown(&id("kiln-1.2"), cx)));
}

#[test]
fn a_box_hidden_by_zoom_opens_on_the_next_press() {
    let mut h = Harness::new("graph-hidden");
    let (_, graph) = open_graph(&mut h);
    grow_second(&mut h, &graph);
    h.press("-");
    assert!(!graph.read_with(&h.cx, |g, cx| g.expanded(&id("kiln-1.2"), cx)));
    h.press("enter");
    super::settings::release(&mut h, "enter");
    rest(&mut h);
    assert!(graph.read_with(&h.cx, |g, cx| g.is_grown(&id("kiln-1.2"), cx)));
    assert_eq!(graph.read_with(&h.cx, |g, _| g.zoom()), 1.0);
    h.finish();
}

#[test]
fn grown_details_scale_with_the_zoom() {
    let mut h = Harness::new("graph-scale");
    let (_, graph) = open_graph(&mut h);
    grow_second(&mut h, &graph);
    let before = spot(&h, &graph, "kiln-1.2").2;
    assert!(before > 0.0);
    h.press("+");
    h.press("+");
    rest(&mut h);
    let after = spot(&h, &graph, "kiln-1.2").2;
    assert!((after - before).abs() <= 3.0, "{before} then {after}");
    h.finish();
}

#[test]
fn arrows_move_from_a_button_inside_a_box() {
    let mut h = Harness::new("graph-button");
    let (_, graph) = open_graph(&mut h);
    grow_second(&mut h, &graph);
    h.press("tab");
    rest(&mut h);
    assert_eq!(focused_box(&mut h, &graph).as_deref(), Some("kiln-1.2"));
    h.press("right");
    assert_eq!(focused_box(&mut h, &graph).as_deref(), Some("kiln-1.3"));
    h.finish();
}

#[test]
fn focus_in_a_hidden_box_moves_to_its_head() {
    let mut h = Harness::new("graph-lost");
    let (_, graph) = open_graph(&mut h);
    grow_second(&mut h, &graph);
    let head = |h: &mut Harness| {
        let graph = graph.clone();
        h.update(|window, cx| graph.read(cx).head_focused(window))
    };
    h.press("tab");
    rest(&mut h);
    assert_eq!(head(&mut h), None);
    assert_eq!(focused_box(&mut h, &graph).as_deref(), Some("kiln-1.2"));
    h.press("-");
    rest(&mut h);
    assert_eq!(head(&mut h).as_deref(), Some("kiln-1.2"));
    h.press("enter");
    super::settings::release(&mut h, "enter");
    rest(&mut h);
    assert_eq!(graph.read_with(&h.cx, |g, _| g.zoom()), 1.0);
    assert_eq!(head(&mut h).as_deref(), Some("kiln-1.2"));
    h.finish();
}

#[test]
fn a_wheel_zoom_that_hides_a_focused_button_keeps_the_pointed_place() {
    let mut h = Harness::new("graph-wheel-lost");
    let (_, graph) = open_graph(&mut h);
    grow_second(&mut h, &graph);
    super::settings::resize(&mut h, 1000.0, 200.0);
    rest(&mut h);
    h.press("tab");
    rest(&mut h);
    let (origin, before, zoom) = graph.read_with(&h.cx, |g, _| (g.origin(), g.pan(), g.zoom()));
    send(
        &mut h,
        PlatformInput::Scroll(ScrollEvent {
            position: point(origin.x + px(40.0), origin.y + px(1.0)),
            delta: ScrollDelta::Pixels(point(px(0.0), px(-40.0))),
            modifiers: Modifiers {
                control: true,
                ..Modifiers::default()
            },
            ..ScrollEvent::default()
        }),
    );
    rest(&mut h);
    let (after, out) = graph.read_with(&h.cx, |g, _| (g.pan(), g.zoom()));
    assert!(out < zoom);
    let anchored = 1.0 - (1.0 - before.1) * out / zoom;
    assert!(
        (after.1 - anchored).abs() < 0.5,
        "{after:?}, not {anchored}"
    );
    let head = h.update(|window, cx| graph.read(cx).head_focused(window));
    assert_eq!(head.as_deref(), Some("kiln-1.2"));
    h.finish();
}

#[test]
fn a_focused_button_off_screen_is_brought_into_view() {
    for (name, height) in [("graph-foot", 280.0), ("graph-foot-tall", 200.0)] {
        let mut h = Harness::new(name);
        let (_, graph) = open_graph(&mut h);
        grow_second(&mut h, &graph);
        super::settings::resize(&mut h, 1000.0, height);
        rest(&mut h);
        let foot = |h: &Harness| graph.read_with(&h.cx, |g, _| g.shows_foot(&id("kiln-1.2")));
        assert!(!foot(&h), "{name}");
        h.press("tab");
        rest(&mut h);
        assert_eq!(focused_box(&mut h, &graph).as_deref(), Some("kiln-1.2"));
        assert!(foot(&h), "{name}");
        h.press("shift-tab");
        rest(&mut h);
        assert!(
            graph.read_with(&h.cx, |g, _| g.shows_head(&id("kiln-1.2"))),
            "{name}"
        );
        h.finish();
    }
}

#[test]
fn tab_does_not_skip_the_first_box_when_it_is_off_screen() {
    let mut h = Harness::new("graph-first");
    let ws = h.open_workspace();
    h.enable_tickets();
    let tickets: Vec<_> = std::iter::once(("kiln-1".to_owned(), None, State::NotStarted, None))
        .chain((1..200).map(|n| {
            (
                format!("kiln-1.{n}"),
                Some("kiln-1".to_owned()),
                State::NotStarted,
                None,
            )
        }))
        .collect();
    write_tickets(&ws, &tickets);
    let graph = graph_tab(&mut h, 200);
    let area = h.area();
    let pane = area.read_with(&h.cx, |a, _| {
        let pane = a.layout().focus();
        a.pane_bounds().borrow()[&(MAIN_WINDOW, pane)]
    });
    send(
        &mut h,
        PlatformInput::Scroll(ScrollEvent {
            position: point(pane.left() + px(40.0), pane.bottom() - px(60.0)),
            delta: ScrollDelta::Pixels(point(px(-3000.0), px(0.0))),
            ..ScrollEvent::default()
        }),
    );
    rest(&mut h);
    assert!(!graph.read_with(&h.cx, |g, _| g.shows(&id("kiln-1"))));
    h.press("tab");
    rest(&mut h);
    assert_eq!(focused_box(&mut h, &graph).as_deref(), Some("kiln-1"));
    assert!(graph.read_with(&h.cx, |g, _| g.shows(&id("kiln-1"))));
    h.finish();
}

#[test]
fn tab_brings_an_offscreen_box_into_view() {
    let mut h = Harness::new("graph-tabbed");
    let ws = h.open_workspace();
    h.enable_tickets();
    let tickets: Vec<_> = std::iter::once(("kiln-1".to_owned(), None, State::NotStarted, None))
        .chain((1..200).map(|n| {
            (
                format!("kiln-1.{n}"),
                Some("kiln-1".to_owned()),
                State::NotStarted,
                None,
            )
        }))
        .collect();
    write_tickets(&ws, &tickets);
    let graph = graph_tab(&mut h, 200);
    h.press("down");
    h.press("down");
    for _ in 0..15 {
        h.press("tab");
    }
    rest(&mut h);
    assert_eq!(focused_box(&mut h, &graph).as_deref(), Some("kiln-1.16"));
    assert!(graph.read_with(&h.cx, |g, _| g.shows(&id("kiln-1.16"))));
    h.finish();
}

#[test]
fn a_graph_tab_comes_back_with_its_pull_request_box() {
    let mut h = Harness::new("graph-restore");
    let ws = h.open_workspace();
    h.enable_tickets();
    let ticket = |id: &str, parent: &str| {
        let parent = (!parent.is_empty()).then(|| parent.to_owned());
        (id.to_owned(), parent, State::NotStarted, None)
    };
    write_tickets(
        &ws,
        &[
            ticket("kiln-1", ""),
            ticket("kiln-1.1", "kiln-1"),
            ticket("kiln-1.1.1", "kiln-1.1"),
        ],
    );
    let facts = PrFacts {
        repo: "one".into(),
        number: 7,
        title: "Part".into(),
        base: "main".into(),
        head: "abc".into(),
        ..PrFacts::default()
    };
    let store = CardStore::new(h.dirs.cards_file());
    pr_card::raise(
        &store,
        &workspace_key_of(&ws),
        &facts,
        (None, "kiln-1.1"),
        "",
    )
    .expect("a pull request card");
    let graph = graph_tab(&mut h, 3);
    h.wait_for("the pull request's box", |h| {
        h.cx.advance_clock(Duration::from_secs(1));
        h.settle();
        spot(h, &graph, "kiln-1.1.1").1 == 264.0
    });
    super::restore::restart(&mut h, ws);
    let area = h.area();
    h.wait_for("the graph tab", |h| {
        area.read_with(&h.cx, |a, _| {
            a.focused_tab().and_then(|t| t.spec.graph).as_deref() == Some("kiln-1")
        })
    });
    let graph = area
        .read_with(&h.cx, |a, _| {
            a.focused_tab()
                .and_then(|t| a.graph_view(t.terminal).cloned())
        })
        .expect("graph view");
    h.wait_for("the pull request's box again", |h| {
        h.cx.advance_clock(Duration::from_secs(1));
        h.settle();
        graph
            .read_with(&h.cx, |g, _| g.spot(&id("kiln-1.1.1")))
            .is_some_and(|spot| spot.1 == 264.0)
    });
    h.finish();
}

#[test]
fn dragging_and_scrolling_move_the_graph() {
    let mut h = Harness::new("graph-drag");
    let (_, graph) = open_graph(&mut h);
    let area = h.area();
    let pane = area.read_with(&h.cx, |a, _| {
        let pane = a.layout().focus();
        a.pane_bounds().borrow()[&(MAIN_WINDOW, pane)]
    });
    let from = point(pane.left() + px(40.0), pane.bottom() - px(60.0));
    let to = point(from.x + px(50.0), from.y + px(30.0));
    let pan = |h: &Harness| graph.read_with(&h.cx, |g, _| g.pan());
    let (x, y) = pan(&h);
    assert_eq!(y, 24.0);
    send(
        &mut h,
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: from,
            click_count: 1,
            ..MouseDownEvent::default()
        }),
    );
    send(
        &mut h,
        PlatformInput::MouseMove(MouseMoveEvent {
            position: to,
            pressed_button: Some(MouseButton::Left),
            ..MouseMoveEvent::default()
        }),
    );
    send(
        &mut h,
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: to,
            click_count: 1,
            ..MouseUpEvent::default()
        }),
    );
    assert_eq!(pan(&h), (x + 50.0, 54.0));
    send(
        &mut h,
        PlatformInput::Scroll(ScrollEvent {
            position: to,
            delta: ScrollDelta::Pixels(point(px(40.0), px(25.0))),
            ..ScrollEvent::default()
        }),
    );
    assert_eq!(pan(&h), (x + 90.0, 79.0));
    h.finish();
}
