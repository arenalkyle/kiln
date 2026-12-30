//! A Session's plan, its acceptance criteria, and what follows from them: the marker, the drift
//! rule and the Primer.
#![allow(clippy::unwrap_used)]

mod common;

use common::Env;
use kiln_core::events::{KilnEvent, append_line, format_ts, kiln_line};
use kiln_core::index::{Index, SyncOptions};
use kiln_core::plan::{Plan, plan_for};
use kiln_core::primer::primer_for;
use kiln_core::session::{Binding, workspace_key_of};
use kiln_core::ticket::{Ticket, set_criterion, tick_criterion};
use time::OffsetDateTime;

/// A Ticket file with a legacy `status`, an unknown key and body text of its own.
fn text(id: &str, status: &str, parent: &str, criteria: &str) -> String {
    format!(
        "---\nid: {id}\ntitle: Ticket {id}\nstatus: {status}\nparent: {parent}\n\
         x-owner: \"kept\"   # as written\ncreated: 2026-01-01T00:00:00Z\n\
         updated: 2026-01-01T00:00:00Z\n---\nIntro\n\n{criteria}"
    )
}

fn criteria(boxes: &str) -> String {
    let mut out = String::from("## Acceptance criteria\n\n");
    for (i, b) in boxes.chars().enumerate() {
        out.push_str(&format!("- [{b}] item {i}\n"));
    }
    out
}

fn add(env: &Env, id: &str, status: &str, parent: &str, body: &str) {
    env.write(&format!("{id}.md"), &text(id, status, parent, body));
}

fn index(env: &Env) -> Index {
    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    index.sync().unwrap();
    index
}

fn ticket(id: &str) -> Binding {
    Binding::Ticket(id.into())
}

fn plan(env: &Env, id: &str) -> Option<Plan> {
    plan_for(&index(env), &ticket(id)).unwrap()
}

#[test]
fn a_parent_and_its_sub_ticket_show_one_plan() {
    let env = Env::new();
    add(&env, "kiln-1", "doing", "null", "");
    add(&env, "kiln-1.1", "done", "kiln-1", &criteria("x "));
    add(&env, "kiln-1.2", "todo", "kiln-1", &criteria(" "));
    add(&env, "kiln-2", "todo", "null", "");

    let parent = plan(&env, "kiln-1").unwrap();
    let child = plan(&env, "kiln-1.1").unwrap();
    assert_eq!((&parent.id, &parent.title), (&child.id, &child.title));
    assert_eq!(parent.phases, child.phases);
    // Both phases with their criteria.
    let counts: Vec<usize> = parent.phases.iter().map(|p| p.criteria.len()).collect();
    assert_eq!(counts, [2, 1]);
    assert_eq!(parent.current, Some(1), "the first that is not Done");
    assert_eq!(child.current, Some(0), "the Session's own");

    assert_eq!(plan(&env, "kiln-2"), None);
    assert_eq!(plan(&env, "kiln-9"), None);
    let index = index(&env);
    assert_eq!(plan_for(&index, &Binding::Scratch).unwrap(), None);
}

#[test]
fn a_ticket_with_a_parent_and_sub_tickets_shows_its_parents_plan() {
    let env = Env::new();
    add(&env, "kiln-1", "todo", "null", "");
    add(&env, "kiln-1.1", "todo", "kiln-1", "");
    add(&env, "kiln-1.1.1", "todo", "kiln-1.1", "");
    assert_eq!(plan(&env, "kiln-1.1").unwrap().id.to_string(), "kiln-1");
}

#[test]
fn only_the_heading_counts_and_the_file_is_read_again() {
    let env = Env::new();
    let body = criteria("x  ") + "\n## Notes\n\n- [x] a\n- [ ] b\n";
    add(&env, "kiln-1", "todo", "null", &body);
    let index = index(&env);
    let marker = || {
        plan_for(&index, &ticket("kiln-1"))
            .unwrap()
            .unwrap()
            .marker()
    };
    assert_eq!(marker(), "1 of 3");
    add(
        &env,
        "kiln-1",
        "todo",
        "null",
        &body.replacen("[ ]", "[x]", 1),
    );
    assert_eq!(marker(), "2 of 3");
}

#[test]
fn the_marker_names_the_phase_and_its_criteria() {
    let env = Env::new();
    add(&env, "kiln-1", "todo", "null", "");
    // Number order: 2 before 10.
    for n in 1..=10 {
        let status = if n < 3 { "done" } else { "todo" };
        let body = if n == 3 {
            criteria("xx   ")
        } else {
            String::new()
        };
        add(&env, &format!("kiln-1.{n}"), status, "kiln-1", &body);
    }
    assert_eq!(
        plan(&env, "kiln-1").unwrap().marker(),
        "Phase 3 of 10 · 2 of 5"
    );
    assert_eq!(plan(&env, "kiln-1.10").unwrap().marker(), "Phase 10 of 10");
    for n in 3..=10 {
        add(&env, &format!("kiln-1.{n}"), "done", "kiln-1", "");
    }
    assert_eq!(plan(&env, "kiln-1").unwrap().marker(), "Phase 10 of 10");
}

#[test]
fn ticking_changes_one_character_and_nothing_else() {
    let env = Env::new();
    let body = criteria("x  ") + "\n## Comments\n\n- 2026-01-01T00:00:00Z user: [ ] hi\n";
    add(&env, "kiln-1", "doing", "null", &body);
    let path = env.path("kiln-1.md");
    let before = env.read("kiln-1.md");

    assert!(set_criterion(&env.ws, &path, 2, true).unwrap());
    let after = env.read("kiln-1.md");
    assert_eq!(after, before.replacen("[ ] item 1", "[x] item 1", 1));
    assert!(
        after.contains("status: doing\n") && after.contains("x-owner: \"kept\"   # as written")
    );

    assert!(!set_criterion(&env.ws, &path, 2, true).unwrap());
    for n in [0, 4] {
        let err = set_criterion(&env.ws, &path, n, true).unwrap_err();
        assert!(err.to_string().contains("no acceptance criterion"), "{err}");
    }
    assert_eq!(env.read("kiln-1.md"), after);

    // A second click puts it back.
    assert!(set_criterion(&env.ws, &path, 2, false).unwrap());
    assert_eq!(env.read("kiln-1.md"), before);
    assert_eq!(Ticket::read(&path).unwrap().render().unwrap(), before);
}

#[test]
fn a_click_on_a_line_that_changed_writes_nothing() {
    let env = Env::new();
    env.write(
        "kiln-1.md",
        &text("kiln-1", "todo", "null", &criteria("  ")),
    );
    let path = env.path("kiln-1.md");
    let before = env.read("kiln-1.md");

    let err = tick_criterion(&env.ws, &path, 2, "item 0", true).unwrap_err();
    assert!(err.to_string().contains("changed on disk"), "{err}");
    assert_eq!(env.read("kiln-1.md"), before);

    assert!(tick_criterion(&env.ws, &path, 2, "item 1", true).unwrap());
    assert_eq!(
        env.read("kiln-1.md"),
        before.replacen("[ ] item 1", "[x] item 1", 1)
    );
}

#[test]
fn a_crlf_file_with_a_bom_keeps_its_bytes() {
    let env = Env::new();
    let raw =
        format!("\u{feff}{}", text("kiln-1", "todo", "null", &criteria(" "))).replace('\n', "\r\n");
    env.write("kiln-1.md", &raw);
    assert!(set_criterion(&env.ws, &env.path("kiln-1.md"), 1, true).unwrap());
    assert_eq!(env.read("kiln-1.md"), raw.replace("[ ]", "[x]"));
}

#[test]
fn tabs_crlf_and_non_ascii_text_survive_a_tick_and_untick() {
    let env = Env::new();
    // Tabs between the list marker and the box.
    let body = "Caf\u{e9} \u{65e5}\u{672c}\t.\n\n## Acceptance criteria\n\n\
                -\t\t[ ] first \u{2713}\n1.  \t[ ] second \u{e9}\n\n## Notes\n\n\tend \u{2014}\n";
    let raw = text("kiln-1", "todo", "null", body).replace('\n', "\r\n");
    env.write("kiln-1.md", &raw);
    let path = env.path("kiln-1.md");

    for (n, item) in [(1, "first"), (2, "second")] {
        assert!(set_criterion(&env.ws, &path, n, true).unwrap());
        let ticked = raw.replace(&format!("[ ] {item}"), &format!("[x] {item}"));
        assert_eq!(env.read("kiln-1.md"), ticked);
        assert!(set_criterion(&env.ws, &path, n, false).unwrap());
        assert_eq!(env.read("kiln-1.md"), raw);
    }
}

/// The other Tickets that drift cards name after `command` in a Session on `bound`.
fn cards_after(env: &Env, session: &str, bound: &str, command: &str) -> Vec<String> {
    let log = env.dirs.events_dir().join(format!("{session}.jsonl"));
    let ts = OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
    let started = KilnEvent::SessionStarted {
        binding: ticket(bound),
        workspace: workspace_key_of(&env.ws),
        cwd: env.ws.root().to_string_lossy().into_owned(),
        agent: "claude".into(),
        branch: None,
        pid: None,
        resumed_from: None,
    };
    append_line(&log, &kiln_line(session, ts, &started)).unwrap();
    let payload = serde_json::json!({
        "hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": command}
    });
    let line = format!(
        "{{\"v\":1,\"ts\":\"{}\",\"session\":\"{session}\",\"payload\":{payload}}}\n",
        format_ts(ts)
    );
    append_line(&log, &line).unwrap();
    index(env)
        .sync_sessions_and_cards(&env.dirs, &[], &SyncOptions::default())
        .unwrap()
        .1
        .into_iter()
        .map(|c| {
            c.title
                .rsplit(' ')
                .next()
                .unwrap()
                .trim_end_matches('?')
                .to_owned()
        })
        .collect()
}

#[test]
fn a_session_changes_tickets_of_its_plan_without_a_card() {
    let env = Env::new();
    add(&env, "kiln-1", "todo", "null", "");
    add(&env, "kiln-1.1", "todo", "kiln-1", "");
    add(&env, "kiln-1.2", "todo", "kiln-1", "");
    add(&env, "kiln-2", "todo", "null", "");
    let inside = "kiln close kiln-1.1 --reason ok; kiln update kiln-1.2 --state done; \
                  kiln comment kiln-1 note; kiln ac kiln-1.2 1";
    for (session, bound) in [
        ("0000aaaaaaaa00000001", "kiln-1"),
        ("0000aaaaaaaa00000002", "kiln-1.1"),
    ] {
        assert!(
            cards_after(&env, session, bound, inside).is_empty(),
            "{bound}"
        );
    }
    let outside = cards_after(
        &env,
        "0000aaaaaaaa00000003",
        "kiln-1.1",
        "kiln close kiln-2 --reason ok",
    );
    assert_eq!(outside, ["kiln-2"]);
    let ticked = cards_after(&env, "0000aaaaaaaa00000004", "kiln-1", "kiln ac kiln-2 1");
    assert_eq!(ticked, ["kiln-2"]);
}

#[test]
fn the_primer_names_the_command_when_the_plan_has_criteria() {
    let env = Env::new();
    add(&env, "kiln-1", "todo", "null", "");
    add(&env, "kiln-1.1", "todo", "kiln-1", "");
    let primer = || primer_for(&env.ws, &env.dirs, &ticket("kiln-1")).unwrap();
    assert!(!primer().contains("kiln ac"));
    add(&env, "kiln-1.1", "todo", "kiln-1", &criteria(" "));
    assert!(primer().contains("kiln ac <id> <n>"));
}

/// Phase 1 Done, phase 2 to be broken, phase 3 after it.
fn three_phases(env: &Env) {
    add(env, "kiln-1", "doing", "null", "");
    add(env, "kiln-1.1", "done", "kiln-1", &criteria("x"));
    add(env, "kiln-1.2", "todo", "kiln-1", &criteria("x "));
    add(env, "kiln-1.3", "todo", "kiln-1", &criteria(" "));
}

fn assert_second_unreadable(plan: &Plan) {
    let got: Vec<_> = plan
        .phases
        .iter()
        .map(|p| (p.id.to_string(), p.unreadable, p.criteria.len()))
        .collect();
    assert_eq!(
        got,
        [
            ("kiln-1.1".into(), false, 1),
            ("kiln-1.2".into(), true, 0),
            ("kiln-1.3".into(), false, 1),
        ]
    );
    assert_eq!(plan.current, Some(1));
    assert_eq!(plan.marker(), "Phase 2 of 3");
}

#[test]
fn a_sub_ticket_that_cannot_be_read_stays_listed() {
    let env = Env::new();
    three_phases(&env);
    let index = index(&env);
    // Gone bad after the sync, so the index still has its rows.
    env.write("kiln-1.2.md", "not a Ticket");
    for id in ["kiln-1", "kiln-1.2"] {
        let plan = plan_for(&index, &ticket(id)).unwrap().unwrap();
        assert_second_unreadable(&plan);
        assert_eq!(plan.phases[1].title, "Ticket kiln-1.2");
    }
}

#[test]
fn a_sub_ticket_that_no_longer_parses_stays_listed() {
    let env = Env::new();
    three_phases(&env);
    index(&env);
    env.write("kiln-1.2.md", "not a Ticket");
    // The sync drops its rows; the file name still says whose it is.
    for id in ["kiln-1", "kiln-1.2"] {
        assert_second_unreadable(&plan(&env, id).unwrap());
    }
}

#[test]
fn an_unparseable_file_belongs_to_the_plan_its_parent_line_names() {
    let env = Env::new();
    add(&env, "kiln-1", "doing", "null", "");
    add(&env, "kiln-2", "todo", "null", "");
    env.write("kiln-7.md", "---\nparent: \"kiln-1\" # moved\n: [\n---\n");
    env.write("kiln-1.1.md", "---\nparent: kiln-2\n: [\n---\n");
    let ids = |id: &str| -> Vec<String> {
        let plan = plan(&env, id).unwrap();
        plan.phases.iter().map(|p| p.id.to_string()).collect()
    };
    assert_eq!(ids("kiln-1"), ["kiln-7"]);
    assert_eq!(ids("kiln-2"), ["kiln-1.1"]);
}
