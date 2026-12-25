//! The Ghosts panel's Tree view (60.1), over Ticket files and a pull request card. Statuses that
//! need a running Session or a Ghost are tested in `core` and `graph_tree.rs`.

use kiln_core::cards::CardStore;
use kiln_core::pr_card::{self, PrFacts};
use kiln_core::session::workspace_key_of;
use kiln_core::ticket::{State, Ticket, TicketId};

use super::Harness;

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
