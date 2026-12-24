#![allow(clippy::unwrap_used)]

use std::io::Write;

use serde_json::json;

use super::*;
use crate::events::{append_line, kiln_line};

struct Fix {
    tmp: tempfile::TempDir,
    ws: Workspace,
    dirs: Dirs,
    at: i64,
}

/// 2026-12-23T10:00:00Z.
const T0: i64 = 1_798_020_000;

fn time(s: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(T0 + s).unwrap()
}

fn append(path: &Path, text: &str) {
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    file.write_all(text.as_bytes()).unwrap();
}

impl Fix {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let ws = Workspace::init(tmp.path().join("ws"), "kiln").unwrap();
        let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
        fs::create_dir_all(dirs.events_dir()).unwrap();
        Self {
            tmp,
            ws,
            dirs,
            at: 0,
        }
    }

    fn log(&self, id: &str) -> PathBuf {
        self.dirs.events_dir().join(format!("{id}.jsonl"))
    }

    fn transcript(&self) -> PathBuf {
        self.tmp.path().join("t.jsonl")
    }

    fn kiln(&mut self, id: &str, event: &KilnEvent) {
        self.at += 1;
        append_line(&self.log(id), &kiln_line(id, time(self.at), event)).unwrap();
    }

    fn start_in(&mut self, id: &str, workspace: String, ticket: Option<&str>) {
        let binding = match ticket {
            Some(t) => Binding::from_json(&json!({"kind": "ticket", "id": t})).unwrap(),
            None => Binding::Scratch,
        };
        self.kiln(
            id,
            &KilnEvent::SessionStarted {
                binding,
                workspace,
                cwd: "/work/repo".into(),
                agent: "claude".into(),
                branch: None,
                pid: None,
                resumed_from: None,
            },
        );
    }

    fn start(&mut self, id: &str, ticket: Option<&str>) {
        self.start_in(id, workspace_key_of(&self.ws), ticket);
    }

    fn hook(&mut self, id: &str, mut payload: Value) {
        self.at += 1;
        payload["transcript_path"] = json!(self.transcript());
        let ts = time(self.at).format(&Rfc3339).unwrap();
        let line = json!({"v": 1, "ts": ts, "session": id, "payload": payload});
        append_line(&self.log(id), &format!("{line}\n")).unwrap();
    }

    fn prompt(&mut self, id: &str, text: &str) {
        self.hook(
            id,
            json!({"hook_event_name": "UserPromptSubmit", "prompt": text}),
        );
    }

    fn text(&self, at: i64, text: &str) {
        self.says(at, json!([{"type": "text", "text": text}]), false);
    }

    fn says(&self, at: i64, content: Value, sidechain: bool) {
        let line = json!({"type": "assistant", "isSidechain": sidechain,
            "timestamp": time(at).format(&Rfc3339).unwrap(),
            "message": {"role": "assistant", "content": content}});
        append(&self.transcript(), &format!("{line}\n"));
    }

    fn index(&self) -> SearchIndex {
        SearchIndex::open(&self.ws, &self.dirs).unwrap()
    }

    fn synced(&self) -> SearchIndex {
        let mut index = self.index();
        index
            .sync(&self.dirs, &TicketNames::default(), &|| false)
            .unwrap();
        index
    }
}

fn find(index: &SearchIndex, text: &str) -> Vec<Hit> {
    let found = index
        .search(&SearchQuery {
            text: text.into(),
            limit: 20,
            ..SearchQuery::default()
        })
        .unwrap();
    found.hits
}

fn kinds(hits: &[Hit]) -> Vec<PieceKind> {
    hits.iter()
        .flat_map(|h| h.excerpts.iter().map(|e| e.kind))
        .collect()
}

#[test]
fn every_kind_is_found_and_tool_output_and_thinking_are_not() {
    let mut f = Fix::new();
    f.start("s1", Some("kiln-7"));
    f.prompt("s1", "please fix the flux capacitor");
    f.hook(
        "s1",
        json!({"hook_event_name": "PreToolUse", "tool_name": "Bash",
            "tool_input": {"command": "cargo nextest run -p gadget"}}),
    );
    f.hook(
        "s1",
        json!({"hook_event_name": "PostToolUse", "tool_name": "Edit",
            "tool_input": {"file_path": "/work/repo/src/sprocket.rs", "new_string": "hidden_contents"},
            "tool_response": "hidden_output"}),
    );
    f.hook(
        "s1",
        json!({"hook_event_name": "Stop", "last_assistant_message": "The widget now works."}),
    );
    f.says(
        3,
        json!([{"type": "thinking", "thinking": "hidden_thought"},
            {"type": "text", "text": "Looking at the doohickey first."}]),
        false,
    );
    f.says(
        3,
        json!([{"type": "text", "text": "hidden_sidechain"}]),
        true,
    );
    let mut index = f.index();
    let mut names = TicketNames::default();
    names.titles.insert("kiln-7".into(), "Time travel".into());
    index.sync(&f.dirs, &names, &|| false).unwrap();

    for (word, kind) in [
        ("capacitor", PieceKind::Prompt),
        ("gadget", PieceKind::Command),
        ("sprocket", PieceKind::File),
        ("widget", PieceKind::Reply),
        ("doohickey", PieceKind::Reply),
        ("travel", PieceKind::Ticket),
        ("kiln-7", PieceKind::Ticket),
    ] {
        let hits = find(&index, word);
        assert_eq!(kinds(&hits), [kind], "{word}");
        assert_eq!(hits[0].ticket.as_deref(), Some("kiln-7"));
        assert_eq!(hits[0].title.as_deref(), Some("Time travel"));
    }
    for hidden in [
        "hidden_contents",
        "hidden_output",
        "hidden_thought",
        "hidden_sidechain",
    ] {
        assert_eq!(find(&index, hidden), [], "{hidden}");
    }
}

/// At `assert_eq!(find(&index, "caf menu"), []);`: Only the last word is a beginning, and a closed
/// phrase is not.
#[test]
fn phrases_beginnings_accents_and_fts_syntax() {
    let mut f = Fix::new();
    f.start("s1", None);
    f.prompt("s1", "Réparer the Café menu before lunch");
    let index = f.synced();
    for found in [
        "cafe",
        "CAFÉ",
        "repar",
        "\"cafe menu\"",
        "\"cafe men",
        "lunch cafe",
        "menu AND",
    ] {
        let hits = find(&index, found);
        assert_eq!(hits.len(), usize::from(found != "menu AND"), "{found}");
    }
    assert_eq!(find(&index, "caf menu"), []);
    assert_eq!(find(&index, "\"menu cafe\""), []);
    assert_eq!(find(&index, "\"cafe men\""), []);
    for hostile in [
        "\"",
        "*",
        "(",
        "a\"b",
        "NEAR(",
        "text:menu",
        "-menu",
        "menu^",
        "' OR 1=1 --",
        "\0",
        "",
    ] {
        find(&index, hostile);
    }
    let hit = &find(&index, "cafe")[0].excerpts[0];
    let (from, to) = hit.marks[0];
    assert_eq!(&hit.text[from..to], "Café");
}

#[test]
fn a_grown_log_and_transcript_are_read_on_and_a_gone_transcript_drops_its_rows() {
    let mut f = Fix::new();
    f.start("s1", None);
    f.prompt("s1", "alpha");
    f.text(2, "bravo");
    let index = f.synced();
    assert_eq!(find(&index, "alpha").len(), 1);
    assert_eq!(find(&index, "bravo").len(), 1);

    f.prompt("s1", "charlie");
    f.text(3, "delta");
    let index = f.synced();
    for word in ["alpha", "bravo", "charlie", "delta"] {
        assert_eq!(kinds(&find(&index, word)).len(), 1, "{word}");
    }

    fs::remove_file(f.transcript()).unwrap();
    let index = f.synced();
    assert_eq!(find(&index, "bravo"), []);
    assert_eq!(find(&index, "delta"), []);
    assert_eq!(find(&index, "alpha").len(), 1);

    fs::remove_file(f.log("s1")).unwrap();
    assert_eq!(find(&f.synced(), "alpha"), []);
}

#[test]
fn a_shared_transcript_gives_each_session_its_own_lines() {
    let mut f = Fix::new();
    f.start("s1", None);
    f.prompt("s1", "one");
    f.kiln("s1", &KilnEvent::TerminalClosed);
    f.at = 1000;
    f.start("s2", None);
    f.prompt("s2", "two");
    f.text(2, "early");
    f.text(1002, "late");
    let index = f.synced();
    for (word, session) in [("early", "s1"), ("late", "s2")] {
        let hits = find(&index, word);
        assert_eq!(hits.len(), 1, "{word}");
        assert_eq!(hits[0].session, session);
    }
}

/// At `let order: Vec<String> = find(&index, "shared")`: Equal matches: the newer Session first.
#[test]
fn other_workspaces_are_left_out_and_filters_narrow() {
    let mut f = Fix::new();
    f.start("s1", Some("kiln-1"));
    f.prompt("s1", "shared words here");
    f.start("s2", Some("kiln-2"));
    f.prompt("s2", "shared words here");
    f.start_in("x", "/elsewhere".into(), None);
    f.prompt("x", "shared words here");
    let index = f.synced();
    let order: Vec<String> = find(&index, "shared")
        .into_iter()
        .map(|h| h.session)
        .collect();
    assert_eq!(order, ["s2", "s1"]);
    let filtered = |ticket: Option<&str>, kind, limit| {
        let query = SearchQuery {
            text: "shared".into(),
            ticket: ticket.map(str::to_owned),
            kind,
            limit,
        };
        index.search(&query).unwrap().hits.len()
    };
    assert_eq!(filtered(Some("KILN-1"), None, 20), 1);
    assert_eq!(filtered(None, Some(PieceKind::Command), 20), 0);
    assert_eq!(filtered(None, None, 1), 1);
}

#[test]
fn a_stopped_sync_says_it_is_not_complete() {
    let mut f = Fix::new();
    f.start("s1", None);
    f.prompt("s1", "alpha");
    let mut index = f.index();
    index
        .sync(&f.dirs, &TicketNames::default(), &|| true)
        .unwrap();
    let query = SearchQuery {
        text: "alpha".into(),
        limit: 20,
        ..SearchQuery::default()
    };
    assert!(!index.search(&query).unwrap().complete);
    index
        .sync(&f.dirs, &TicketNames::default(), &|| false)
        .unwrap();
    let found = index.search(&query).unwrap();
    assert!(found.complete && found.hits.len() == 1);
}

#[test]
fn a_broken_index_is_rebuilt_and_a_newer_one_is_left_alone() {
    let mut f = Fix::new();
    f.start("s1", None);
    f.prompt("s1", "alpha");
    let path = search_path(&f.ws, &f.dirs);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "not a database".repeat(100)).unwrap();
    assert_eq!(find(&f.synced(), "alpha").len(), 1);

    let set = |v: u32| {
        Connection::open(&path)
            .unwrap()
            .execute(
                "UPDATE meta SET value = ?1 WHERE key = 'schema_version'",
                [v.to_string()],
            )
            .unwrap();
    };
    set(0);
    assert_eq!(find(&f.index(), "alpha"), []);
    assert_eq!(find(&f.synced(), "alpha").len(), 1);
    set(SCHEMA_VERSION + 1);
    assert!(SearchIndex::open(&f.ws, &f.dirs).is_err());
    let kept: i64 = Connection::open(&path)
        .unwrap()
        .query_row("SELECT count(*) FROM pieces", [], |r| r.get(0))
        .unwrap();
    assert_eq!(kept, 1);
}
