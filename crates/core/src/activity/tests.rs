#![allow(clippy::unwrap_used)]

use std::time::Instant;

use super::*;
use crate::events::parse_line;

fn line(secs: u32, payload: &str) -> String {
    format!(
        "{{\"v\":1,\"ts\":\"2026-12-21T10:{:02}:{:02}.000Z\",\"session\":\"s1\",\"payload\":{payload}}}\n",
        secs / 60,
        secs % 60
    )
}

fn pre(tool: &str, input: &str) -> String {
    format!(
        r#"{{"session_id":"abc","cwd":"/repo","hook_event_name":"PreToolUse","tool_name":"{tool}","tool_input":{input}}}"#
    )
}

fn post(tool: &str, input: &str, response: &str) -> String {
    format!(
        r#"{{"session_id":"abc","cwd":"/repo","hook_event_name":"PostToolUse","tool_name":"{tool}","tool_input":{input},"tool_response":{response}}}"#
    )
}

fn track(ctx: &PathCtx, lines: &[(u32, String)]) -> ActivityTracker {
    let mut t = ActivityTracker::new(ctx.clone());
    for (s, p) in lines {
        t.push(&parse_line(line(*s, p).trim_end()).unwrap());
    }
    t
}

fn unix() -> PathCtx {
    PathCtx::new("/repo", "/repo")
}

#[test]
fn each_tool_maps_to_a_kind() {
    let t = track(
        &unix(),
        &[
            (
                1,
                post(
                    "Read",
                    r#"{"file_path":"/repo/src/a.rs"}"#,
                    r#"{"type":"text"}"#,
                ),
            ),
            (
                2,
                post(
                    "Edit",
                    r#"{"file_path":"/repo/src/a.rs","old_string":"x","new_string":"y"}"#,
                    r#"{"filePath":"/repo/src/a.rs"}"#,
                ),
            ),
            (
                3,
                post(
                    "MultiEdit",
                    r#"{"file_path":"/repo/b.rs","edits":[]}"#,
                    r#"{}"#,
                ),
            ),
            (
                4,
                post(
                    "NotebookEdit",
                    r#"{"notebook_path":"/repo/n.ipynb","new_source":"x"}"#,
                    r#"{}"#,
                ),
            ),
            (
                5,
                post(
                    "Write",
                    r#"{"file_path":"/repo/c.txt","content":"hi"}"#,
                    r#"{"type":"create","filePath":"/repo/c.txt","content":"hi","structuredPatch":[]}"#,
                ),
            ),
            (
                6,
                post(
                    "Write",
                    r#"{"file_path":"/repo/d.txt","content":"hi"}"#,
                    r#"{"type":"update","filePath":"/repo/d.txt"}"#,
                ),
            ),
            (
                7,
                post(
                    "Grep",
                    r#"{"pattern":"TODO","path":"/repo/src"}"#,
                    r#"{"mode":"files_with_matches"}"#,
                ),
            ),
            (
                8,
                post("Glob", r#"{"pattern":"**/*.rs"}"#, r#"{"filenames":[]}"#),
            ),
            (
                9,
                post(
                    "Bash",
                    r#"{"command":"cargo test\n  --workspace"}"#,
                    r#"{"stdout":"ok"}"#,
                ),
            ),
            (10, post("WebFetch", r#"{"url":"https://x"}"#, r#"{}"#)),
        ],
    );
    let got: Vec<(ActivityKind, Option<&str>, Option<&str>)> = t
        .entries()
        .iter()
        .map(|e| (e.kind, e.path.as_deref(), e.detail.as_deref()))
        .collect();
    use ActivityKind::*;
    assert_eq!(
        got,
        vec![
            (Read, Some("src/a.rs"), None),
            (Edited, Some("src/a.rs"), None),
            (Edited, Some("b.rs"), None),
            (Edited, Some("n.ipynb"), None),
            (Created, Some("c.txt"), None),
            (Edited, Some("d.txt"), None),
            (Searched, None, Some("TODO in src")),
            (Searched, None, Some("**/*.rs")),
            (Command, None, Some("cargo test --workspace")),
        ]
    );
}

#[test]
fn commands_are_cut_at_80_characters() {
    let long = "x".repeat(200);
    let t = track(
        &unix(),
        &[(1, pre("Bash", &format!(r#"{{"command":"{long}"}}"#)))],
    );
    assert_eq!(
        t.entries()[0].detail.as_deref().unwrap().chars().count(),
        COMMAND_CHARS
    );
}

/// At `assert_eq!(t.entries()[1].kind, …`: A call with no Post yet (still running) still shows.
#[test]
fn pre_and_post_of_one_call_are_one_entry() {
    let input = r#"{"file_path":"/repo/a.txt"}"#;
    let t = track(
        &unix(),
        &[
            (1, pre("Read", input)),
            (2, post("Read", input, r#"{}"#)),
            (3, pre("Edit", r#"{"file_path":"/repo/b.txt"}"#)),
        ],
    );
    assert_eq!(t.entries().len(), 2);
    assert_eq!(t.entries()[0].count, 1);
    assert_eq!(t.entries()[1].kind, ActivityKind::Edited);
}

#[test]
fn write_create_is_learned_from_the_post_response() {
    let input = r#"{"file_path":"/repo/new.txt","content":"x"}"#;
    let t = track(
        &unix(),
        &[
            (1, pre("Write", input)),
            (2, post("Write", input, r#"{"type":"create"}"#)),
        ],
    );
    assert_eq!(t.entries().len(), 1);
    assert_eq!(t.entries()[0].kind, ActivityKind::Created);
}

#[test]
fn consecutive_identical_steps_merge_with_a_count() {
    let read = r#"{"file_path":"/repo/a.txt"}"#;
    let t = track(
        &unix(),
        &[
            (1, post("Read", read, "{}")),
            (5, post("Read", read, "{}")),
            (9, post("Read", read, "{}")),
            (12, post("Edit", read, "{}")),
            (13, post("Read", read, "{}")),
        ],
    );
    let counts: Vec<u32> = t.entries().iter().map(|e| e.count).collect();
    assert_eq!(counts, [3, 1, 1]);
    let first = &t.entries()[0];
    assert!(first.last_ts > first.ts);
}

#[test]
fn sub_agent_steps_are_flagged_and_not_merged_with_the_main_agent() {
    let with_agent = |tool: &str| {
        format!(
            r#"{{"hook_event_name":"PostToolUse","tool_name":"{tool}","tool_input":{{"file_path":"/repo/a.txt"}},"tool_response":{{}},"agent_id":"sub-1"}}"#
        )
    };
    let t = track(
        &unix(),
        &[
            (1, post("Read", r#"{"file_path":"/repo/a.txt"}"#, "{}")),
            (2, with_agent("Read")),
        ],
    );
    assert_eq!(t.entries().len(), 2);
    assert!(!t.entries()[0].subagent);
    assert!(t.entries()[1].subagent);
    let files = by_file(t.entries());
    assert_eq!(files.len(), 1);
    assert!(!files[0].subagent_only);
}

/// At `let win = PathCtx::new(r"C:\Dev\repo", …`: Windows paths, both separator styles, any
/// drive-letter case.
///
/// At `assert_eq!(win.normalize(r"C:\Other\f.txt"), …`: Outside the repository: absolute, forward
/// slashes.
///
/// At `let u = PathCtx::new("/home/u/repo", …`: Unix.
///
/// At `assert_eq!(u.normalize("/HOME/u/repo/a"), …`: Unix paths are case-sensitive.
#[test]
fn paths_normalise_across_separator_styles_and_roots() {
    let win = PathCtx::new(r"C:\Dev\repo", r"C:\Dev\repo\sub");
    assert_eq!(win.normalize(r"C:\Dev\repo\src\a.rs"), "src/a.rs");
    assert_eq!(win.normalize("c:/dev/repo/src/a.rs"), "src/a.rs");
    assert_eq!(win.normalize(r"..\top.txt"), "top.txt");
    assert_eq!(win.normalize("x.txt"), "sub/x.txt");
    assert_eq!(win.normalize(r"C:\Dev\repo"), ".");
    assert_eq!(win.normalize(r"\\?\C:\Dev\repo\z.txt"), "z.txt");
    assert_eq!(win.normalize(r"C:\Other\f.txt"), "C:/Other/f.txt");
    assert_eq!(win.normalize(r"C:\Dev\repo2\f.txt"), "C:/Dev/repo2/f.txt");
    let u = PathCtx::new("/home/u/repo", "/home/u/repo");
    assert_eq!(u.normalize("/home/u/repo/a/./b/../c.rs"), "a/c.rs");
    assert_eq!(
        u.normalize("/home/u/repository/c.rs"),
        "/home/u/repository/c.rs"
    );
    assert_eq!(u.normalize("/etc/hosts"), "/etc/hosts");
    assert_eq!(u.normalize("rel/p.rs"), "rel/p.rs");
    assert_eq!(u.normalize("/HOME/u/repo/a"), "/HOME/u/repo/a");
}

/// At `assert_eq!(kinds, [Created, Edited, Edited, …`: An Edit tool call never becomes Created; a
/// Read stays a Read.
#[test]
fn created_and_deleted_come_from_the_diff() {
    let at = OffsetDateTime::UNIX_EPOCH;
    let entry = |kind, path: &str, tool: &str| ActivityEntry {
        ts: at,
        last_ts: at,
        kind,
        path: Some(path.to_owned()),
        detail: None,
        tool: tool.to_owned(),
        subagent: false,
        count: 1,
    };
    let change = |status, path: &str| FileChange {
        path: path.to_owned(),
        old_path: None,
        status,
        added: Some(1),
        removed: Some(0),
    };
    let mut entries = vec![
        entry(ActivityKind::Edited, "new.txt", "Write"),
        entry(ActivityKind::Edited, "old.txt", "Write"),
        entry(ActivityKind::Edited, "edited.txt", "Edit"),
        entry(ActivityKind::Edited, "gone.txt", "Edit"),
        entry(ActivityKind::Read, "gone.txt", "Read"),
    ];
    apply_diff(
        &mut entries,
        &[
            change('A', "new.txt"),
            change('M', "old.txt"),
            change('A', "edited.txt"),
            change('D', "gone.txt"),
        ],
    );
    let kinds: Vec<ActivityKind> = entries.iter().map(|e| e.kind).collect();
    use ActivityKind::*;
    assert_eq!(kinds, [Created, Edited, Edited, Deleted, Read]);
}

#[test]
fn grouping_counts_reads_and_edits_and_orders_by_last_touch() {
    let t = track(
        &unix(),
        &[
            (1, post("Read", r#"{"file_path":"/repo/a.txt"}"#, "{}")),
            (2, post("Read", r#"{"file_path":"/repo/b.txt"}"#, "{}")),
            (3, post("Edit", r#"{"file_path":"/repo/a.txt"}"#, "{}")),
            (4, post("Edit", r#"{"file_path":"/repo/a.txt"}"#, "{}")),
            (5, post("Grep", r#"{"pattern":"x"}"#, "{}")),
        ],
    );
    let files = by_file(t.entries());
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].path, "a.txt");
    assert_eq!((files[0].reads, files[0].edits), (1, 2));
    assert_eq!(files[0].last_kind, ActivityKind::Edited);
    assert_eq!(files[1].path, "b.txt");
    assert_eq!((files[1].reads, files[1].edits), (1, 0));
}

/// At `let more = line(2, &post("Edit", …`: Append a whole line and half of another: only the whole
/// one counts.
///
/// At `fs::write`: A log that shrank (rebuilt) starts over.
#[test]
fn the_cache_reads_only_new_lines() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("s1.jsonl");
    fs::write(
        &log,
        line(1, &post("Read", r#"{"file_path":"/repo/a.txt"}"#, "{}")),
    )
    .unwrap();
    let mut cache = ActivityCache::default();
    let ctx = unix();
    assert_eq!(
        cache.refreshed("s1", &log, &ctx).unwrap().entries().len(),
        1
    );
    let first_offset = cache.refreshed("s1", &log, &ctx).unwrap().offset();
    assert_eq!(first_offset, fs::metadata(&log).unwrap().len());

    let more = line(2, &post("Edit", r#"{"file_path":"/repo/b.txt"}"#, "{}"));
    let half = line(3, &post("Read", r#"{"file_path":"/repo/c.txt"}"#, "{}"));
    let mut f = fs::OpenOptions::new().append(true).open(&log).unwrap();
    use std::io::Write;
    f.write_all(more.as_bytes()).unwrap();
    f.write_all(&half.as_bytes()[..half.len() / 2]).unwrap();
    let t = cache.refreshed("s1", &log, &ctx).unwrap();
    assert_eq!(t.entries().len(), 2);
    assert_eq!(t.offset(), first_offset + more.len() as u64);
    f.write_all(&half.as_bytes()[half.len() / 2..]).unwrap();
    let t = cache.refreshed("s1", &log, &ctx).unwrap();
    assert_eq!(t.entries().len(), 3);

    fs::write(
        &log,
        line(1, &post("Read", r#"{"file_path":"/repo/z.txt"}"#, "{}")),
    )
    .unwrap();
    let t = cache.refreshed("s1", &log, &ctx).unwrap();
    assert_eq!(t.entries().len(), 1);
    assert_eq!(t.entries()[0].path.as_deref(), Some("z.txt"));
}

/// At `assert!(group.as_millis() < 1000, "grouping took …`: Generous: it takes a few ms locally; 1
/// s still catches quadratic blow-ups but not a busy CI machine (parallel tests).
///
/// At `let started = Instant::now();`: A refresh with nothing new is free.
#[test]
fn fifty_thousand_events_group_quickly() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("s1.jsonl");
    let mut text = String::new();
    for i in 0..50_000u32 {
        let file = format!(r#"{{"file_path":"/repo/src/m{}/f{}.rs"}}"#, i % 50, i % 700);
        let tool = if i % 4 == 0 { "Edit" } else { "Read" };
        text.push_str(&line(i % 3600, &post(tool, &file, "{}")));
    }
    fs::write(&log, text).unwrap();
    let mut t = ActivityTracker::new(unix());
    let started = Instant::now();
    t.refresh(&log).unwrap();
    let parse = started.elapsed();
    assert_eq!(t.offset(), fs::metadata(&log).unwrap().len());
    let started = Instant::now();
    let files = by_file(t.entries());
    let group = started.elapsed();
    println!(
        "activity: parse {parse:?}, group {group:?} ({} files)",
        files.len()
    );
    assert!(!files.is_empty());
    assert!(group.as_millis() < 1000, "grouping took {group:?}");
    let started = Instant::now();
    t.refresh(&log).unwrap();
    assert!(started.elapsed().as_millis() < 1000);
}

/// At `let ctx = PathCtx::new("/real/repo", …`: The agent was started through a link (or a short
/// Windows name); git reports the real path.
#[test]
fn an_aliased_session_folder_still_normalises_against_the_git_root() {
    let ctx = PathCtx::new("/real/repo", "/link/repo/sub").with_alias("/link/repo", "/real/repo");
    assert_eq!(ctx.normalize("/link/repo/src/a.rs"), "src/a.rs");
    assert_eq!(ctx.normalize("/link/repo"), ".");
    assert_eq!(ctx.normalize("x.rs"), "sub/x.rs");
    assert_eq!(ctx.normalize("/real/repo/b.rs"), "b.rs");
    assert_eq!(ctx.normalize("/link/other/c.rs"), "/link/other/c.rs");
    assert!(
        PathCtx::new("/r", "/r")
            .with_alias("/r", "/r")
            .aliases
            .is_empty()
    );
}

#[test]
fn powershell_is_a_command_and_a_failed_call_adds_no_second_step() {
    let input = r#"{"command":"cargo test"}"#;
    let failed = format!(
        r#"{{"cwd":"/repo","hook_event_name":"PostToolUseFailure","tool_name":"PowerShell","tool_input":{input},"error":"Exit code 1"}}"#
    );
    let t = track(&unix(), &[(1, pre("PowerShell", input)), (2, failed)]);
    assert_eq!(t.entries().len(), 1);
    assert_eq!(t.entries()[0].kind, ActivityKind::Command);
    assert_eq!(t.entries()[0].count, 1);
    assert!(t.pending.is_empty());
}
