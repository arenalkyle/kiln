#![allow(clippy::unwrap_used)]

use serde_json::{Value, json};

use super::*;
use crate::events::{format_ts, parse_line};

fn record(session: &str, sec: usize, payload: &Value) -> Record {
    let at = 1_800_000_000 + i64::try_from(sec).unwrap();
    let ts = OffsetDateTime::from_unix_timestamp(at).unwrap();
    let line = json!({"v": 1, "ts": format_ts(ts), "session": session, "payload": payload});
    parse_line(&line.to_string()).unwrap()
}

#[derive(Clone, Copy)]
enum E<'a> {
    Prompt,
    Sh(&'a str),
    Grep(&'a str),
    Glob(&'a str),
    Read(&'a str),
    Edit,
}

fn records(session: &str, events: &[E]) -> Vec<Record> {
    events
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let (tool, input) = match e {
                E::Prompt => {
                    let p = json!({"hook_event_name": "UserPromptSubmit", "prompt": "go"});
                    return record(session, i, &p);
                }
                E::Sh(c) => ("Bash", json!({"command": c})),
                E::Grep(p) => ("Grep", json!({"pattern": p})),
                E::Glob(p) => ("Glob", json!({"pattern": p})),
                E::Read(p) => ("Read", json!({"file_path": p})),
                E::Edit => ("Edit", json!({"file_path": "a.rs"})),
            };
            let p = json!({"hook_event_name": "PostToolUse", "tool_name": tool,
                "tool_input": input});
            record(session, i, &p)
        })
        .collect()
}

fn steps(session: &str, events: &[E]) -> SessionSteps {
    SessionSteps::from_records(session, &records(session, events))
}

fn run(sessions: &[SessionSteps]) -> Vec<Candidate> {
    detect(sessions, &Thresholds::default())
}

fn previews(c: &Candidate) -> Vec<&str> {
    c.steps
        .iter()
        .filter_map(|s| s.preview.as_deref())
        .collect()
}

const CLIPPY: &str = "cargo clippy --workspace --all-targets -- -D warnings";

#[test]
fn repeated_needs_three_in_one_session_or_two_sessions() {
    use E::{Edit, Sh};
    let twice = steps("a", &[Sh(CLIPPY), Edit, Sh(CLIPPY)]);
    assert!(run(std::slice::from_ref(&twice)).is_empty());

    let thrice = steps("a", &[Sh(CLIPPY), Edit, Sh(CLIPPY), Edit, Sh(CLIPPY)]);
    let found = run(&[thrice]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kind, CandidateKind::Repeated);
    assert_eq!(found[0].occurrences.len(), 3);

    let across = run(&[twice, steps("b", &[Sh(CLIPPY)])]);
    assert_eq!(across[0].occurrences.len(), 3);
    assert_eq!(across[0].sessions().len(), 2);
}

#[test]
fn everyday_commands_are_not_candidates() {
    use E::{Edit, Sh};
    let mut events = Vec::new();
    for _ in 0..5 {
        events.extend([
            Sh("git status"),
            Sh("cd /w && git diff --stat HEAD | head -20"),
            Sh("cargo test"),
            Sh("kiln show kiln-1 --json --workspace /w"),
            Edit,
        ]);
    }
    assert!(run(&[steps("a", &events)]).is_empty());
}

#[test]
fn a_run_of_commands_is_one_path_and_its_pieces_are_dropped() {
    use E::{Edit, Sh};
    let mut events = Vec::new();
    for _ in 0..3 {
        events.extend([
            Sh("npm run build"),
            Sh("git status"),
            Sh("npm run deploy"),
            Edit,
        ]);
    }
    let found = run(&[steps("a", &events)]);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(previews(&found[0]), ["npm run build", "npm run deploy"]);
    assert_eq!(found[0].occurrences.len(), 3);
}

#[test]
fn back_to_back_repeats_do_not_form_a_path() {
    let found = run(&[steps("a", &[E::Sh(CLIPPY); 4])]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].steps.len(), 1);
    assert_eq!(found[0].occurrences.len(), 4);
}

#[test]
fn a_prompt_or_edit_ends_a_path() {
    use E::{Edit, Prompt, Sh};
    let mut events = Vec::new();
    for sep in [Prompt, Edit, Prompt] {
        events.extend([Sh("npm run build"), sep, Sh("npm run deploy"), Edit]);
    }
    assert!(run(&[steps("a", &events)]).is_empty());
}

#[test]
fn long_commands_count_once_but_not_heredocs_or_quoted_separators() {
    use E::Sh;
    let chain = "cargo build && cargo run -- a | tee log && ./check.sh log";
    let found = run(&[steps("a", &[Sh(chain)])]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kind, CandidateKind::Long);

    let quoted = "jq 'a | b | c | d' x.json";
    let heredoc = "tee f <<'EOF'\na; b; c; d\nEOF";
    let redirect = "make a 2>&1 && make b 2>&1";
    assert!(run(&[steps("a", &[Sh(quoted), Sh(heredoc), Sh(redirect)])]).is_empty());
    assert_eq!(parts("a \\\n  --flag; b \"x;y\"").len(), 2);
}

#[test]
fn multi_hop_lookup_across_tools_and_order() {
    use E::{Edit, Glob, Grep, Read, Sh};
    let first = steps(
        "a",
        &[
            Glob("**/*.rs"),
            Grep("Session"),
            Read("src/a.rs"),
            Sh("rg -n struct crates"),
            Read("src/b.rs"),
            Edit,
        ],
    );
    let found = run(std::slice::from_ref(&first));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kind, CandidateKind::Lookup);
    assert_eq!(found[0].steps.len(), 5);

    let again = steps(
        "b",
        &[
            Grep("Session"),
            Glob("**/*.rs"),
            Sh("rg -n struct crates"),
            Read("src/a.rs"),
            Read("src/b.rs"),
        ],
    );
    let both = run(&[again, first]);
    assert_eq!(both.len(), 1);
    assert_eq!(both[0].occurrences.len(), 2);
    assert_eq!(both[0].key, found[0].key);
}

#[test]
fn short_or_searchless_chains_are_not_lookups() {
    use E::{Grep, Read};
    let one_search = steps(
        "a",
        &[
            Grep("x"),
            Read("a"),
            Read("b"),
            Read("c"),
            Read("d"),
            Read("e"),
        ],
    );
    let short = steps("b", &[Grep("x"), Grep("y"), Read("a"), Read("b")]);
    assert!(run(&[one_search, short]).is_empty());
}

#[test]
fn pre_only_and_subagent_calls_do_not_count() {
    let records: Vec<Record> = (0..4)
        .flat_map(|i| {
            let pre = json!({"hook_event_name": "PreToolUse", "tool_name": "Bash",
                "tool_input": {"command": CLIPPY}});
            let sub = json!({"hook_event_name": "PostToolUse", "tool_name": "Bash",
                "agent_id": "s1", "tool_input": {"command": CLIPPY}});
            [record("a", i, &pre), record("a", i, &sub)]
        })
        .collect();
    assert!(run(&[SessionSteps::from_records("a", &records)]).is_empty());
}

#[test]
fn secrets_get_no_preview_and_the_text_stays_in_the_log() {
    let cmd = "curl -H 'Authorization: Bearer abc123' https://example.test/api/items";
    let recs = records("a", &[E::Sh(cmd); 3]);
    let found = run(&[SessionSteps::from_records("a", &recs)]);
    assert!(found[0].maybe_secret);
    assert_eq!(found[0].steps[0].preview, None);
    assert!(!format!("{found:?}").contains("abc123"));
    assert_eq!(
        command_at(&recs, &found[0].occurrences[0].refs[0]),
        Some(cmd)
    );
}

#[test]
fn secret_heuristic() {
    for s in [
        "GH_TOKEN=x gh api",
        "psql postgres://me:pw@host/db",
        "curl -u me:pw https://x.test",
        "echo sk-ant-api03abcdefghij",
        "export OPENAI_API_KEY=1",
    ] {
        assert!(looks_secret(s), "{s}");
    }
    for s in [
        "cargo test",
        "kiln show task-1",
        "git clone git@host:a/b.git",
    ] {
        assert!(!looks_secret(s), "{s}");
    }
}

#[test]
fn result_does_not_depend_on_session_order_and_previews_are_cut() {
    use E::Sh;
    let long = format!("make {}", "x".repeat(300));
    let a = steps("a", &[Sh(CLIPPY), Sh(&long)]);
    let b = steps("b", &[Sh(CLIPPY)]);
    let one = run(&[a.clone(), b.clone()]);
    assert_eq!(one, run(&[b, a]));
    assert_eq!(one.len(), 2);
    for c in &one {
        assert!(
            previews(c)
                .iter()
                .all(|p| p.chars().count() <= COMMAND_CHARS)
        );
    }
}
