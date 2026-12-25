#![allow(clippy::unwrap_used)]

use super::*;
use crate::session::Binding;

const A: &str = "0000aaaaaaaa00000001";
const B: &str = "0000bbbbbbbb00000002";
const PID: u32 = 7;

fn at(secs: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000 + secs).unwrap()
}

struct World {
    tmp: tempfile::TempDir,
    ws: Workspace,
    dirs: Dirs,
    sessions: Vec<SessionRecord>,
}

impl World {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let ws = Workspace::init(tmp.path().join("ws"), "kiln").unwrap();
        let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
        fs::create_dir_all(dirs.events_dir()).unwrap();
        Self {
            tmp,
            ws,
            dirs,
            sessions: Vec::new(),
        }
    }

    fn transcript(&self, name: &str) -> PathBuf {
        self.tmp.path().join(format!("{name}.jsonl"))
    }

    /// Adds a running Session started at `start`, bound to `ticket`.
    fn session(&mut self, id: &str, start: i64, ticket: &str) {
        self.sessions.push(SessionRecord {
            id: id.to_owned(),
            state: SessionState::Running,
            binding: Binding::Ticket(ticket.to_owned()),
            workspace: String::new(),
            cwd: String::new(),
            agent: "claude".into(),
            branch: None,
            terminal: None,
            pid: Some(PID),
            started_at: at(start),
            last_event_at: None,
            ended_at: None,
            end_reason: None,
            exit_code: None,
            agent_session: None,
            events: 0,
            subagent_events: 0,
            prompts: 0,
            tools: 0,
            skipped_lines: 0,
            account: None,
        });
    }

    /// Logs that `id` named `transcript`.
    fn name(&self, id: &str, transcript: &Path) {
        let payload = json!({
            "hook_event_name": "UserPromptSubmit", "prompt": "hi",
            "transcript_path": transcript.to_string_lossy(),
        });
        let line = format!(
            "{{\"v\":1,\"ts\":\"{}\",\"session\":\"{id}\",\"payload\":{payload}}}\n",
            format_ts(at(0))
        );
        append(&self.dirs.events_dir().join(format!("{id}.jsonl")), &line);
    }

    fn end(&mut self, id: &str, secs: i64) {
        let s = self.sessions.iter_mut().find(|s| s.id == id).unwrap();
        s.state = SessionState::Ended;
        s.ended_at = Some(at(secs));
    }

    fn total(&self, ticket: &str) -> TicketTotal {
        UsageCounter::default().ticket_total(&self.ws, &self.dirs, &self.sessions, ticket)
    }

    fn record(&self, counter: &mut UsageCounter, secs: i64) {
        counter.record_due(&self.ws, &self.dirs, &self.sessions, PID, at(secs));
    }

    fn read(&self, id: &str) -> Value {
        serde_json::from_str(&fs::read_to_string(record_path(&self.ws, id)).unwrap()).unwrap()
    }
}

fn append(path: &Path, text: &str) {
    use std::io::Write;
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    f.write_all(text.as_bytes()).unwrap();
}

/// One assistant message with `out` output tokens.
fn say(path: &Path, id: &str, secs: i64, out: u64) {
    let line = json!({
        "type": "assistant", "timestamp": format_ts(at(secs)), "requestId": id,
        "message": {"id": id, "role": "assistant", "model": "claude-opus-5-6",
            "usage": {"output_tokens": out}},
    });
    append(path, &format!("{line}\n"));
}

fn out(total: &TicketTotal) -> u64 {
    total.total().output
}

#[test]
fn a_resumed_conversation_is_split_by_start_time() {
    for second in ["kiln-1", "kiln-2"] {
        let mut w = World::new();
        let t = w.transcript("t");
        w.session(A, 0, "kiln-1");
        w.session(B, 100, second);
        w.name(A, &t);
        w.name(B, &t);
        say(&t, "m1", 10, 1);
        say(&t, "m2", 110, 2);
        if second == "kiln-1" {
            let total = w.total("KILN-1");
            assert_eq!((out(&total), total.sessions), (3, 2));
        } else {
            assert_eq!(out(&w.total("kiln-1")), 1);
            assert_eq!(out(&w.total("kiln-2")), 2);
        }
    }
}

#[test]
fn clear_sub_agents_and_repeats_count_once_each() {
    let mut w = World::new();
    let (first, second) = (w.transcript("first"), w.transcript("second"));
    w.session(A, 0, "kiln-1");
    w.name(A, &first);
    w.name(A, &second);
    say(&first, "m1", 10, 1);
    say(&first, "m1", 11, 5);
    say(&second, "m2", 20, 10);
    let sub = first.with_extension("").join("subagents").join("a.jsonl");
    say(&sub, "m3", 12, 100);
    say(&sub, "m1", 12, 3);
    let total = w.total("kiln-1");
    assert_eq!((out(&total), total.sessions, total.unrecorded), (115, 1, 0));
    assert_eq!(total.models.keys().collect::<Vec<_>>(), ["claude-opus-5-6"]);
}

#[test]
fn records_are_written_when_due_and_keep_unknown_keys() {
    let mut w = World::new();
    let t = w.transcript("t");
    w.session(A, 0, "kiln-1");
    w.name(A, &t);
    let mut counter = UsageCounter::default();
    w.record(&mut counter, 1);
    assert!(!record_path(&w.ws, A).exists(), "no transcript yet");
    say(&t, "m1", 10, 1);
    w.record(&mut counter, 11);
    assert_eq!(w.read(A)["ticket"], "kiln-1");
    assert_eq!(w.read(A)["models"]["claude-opus-5-6"]["output"], 1);

    let mut doc = w.read(A);
    doc["later"] = json!(true);
    doc["models"]["claude-opus-5-6"]["extra"] = json!(9);
    fs::write(record_path(&w.ws, A), doc.to_string()).unwrap();
    say(&t, "m2", 20, 2);
    w.record(&mut counter, 100);
    assert_eq!(w.read(A)["models"]["claude-opus-5-6"]["output"], 1);
    w.record(&mut counter, 400);
    assert_eq!(w.read(A)["models"]["claude-opus-5-6"]["output"], 3);
    assert_eq!(w.read(A)["models"]["claude-opus-5-6"]["extra"], 9);
    assert_eq!(w.read(A)["later"], true);

    say(&t, "m3", 401, 4);
    counter.record_running(&w.ws, &w.dirs, &w.sessions, PID, at(402));
    assert_eq!(w.read(A)["models"]["claude-opus-5-6"]["output"], 7);
    say(&t, "m4", 403, 8);
    w.end(A, 404);
    w.record(&mut counter, 405);
    assert_eq!(w.read(A)["models"]["claude-opus-5-6"]["output"], 15);
}

#[test]
fn another_kilns_running_session_is_not_written() {
    let mut w = World::new();
    let t = w.transcript("t");
    w.session(A, 0, "kiln-1");
    w.sessions[0].pid = Some(PID + 1);
    w.name(A, &t);
    say(&t, "m1", 10, 1);
    w.record(&mut UsageCounter::default(), 11);
    assert!(!record_path(&w.ws, A).exists());
}

/// At `assert_eq!(w.total("kiln-1").sessions, 0);`: The log's binding wins before the record is
/// rewritten.
#[test]
fn a_rebind_moves_the_whole_session() {
    let mut w = World::new();
    let t = w.transcript("t");
    w.session(A, 0, "kiln-1");
    w.name(A, &t);
    say(&t, "m1", 10, 1);
    let mut counter = UsageCounter::default();
    w.record(&mut counter, 11);
    w.end(A, 12);
    w.record(&mut counter, 13);
    w.sessions[0].binding = Binding::Ticket("kiln-2".into());
    assert_eq!(w.total("kiln-1").sessions, 0);
    assert_eq!(out(&w.total("kiln-2")), 1);
    fs::remove_file(&t).unwrap();
    w.record(&mut counter, 14);
    assert_eq!(w.read(A)["ticket"], "kiln-2");
    assert_eq!(w.read(A)["models"]["claude-opus-5-6"]["output"], 1);
}

#[test]
fn a_transcript_gone_is_unrecorded_before_a_record_and_kept_after_one() {
    let mut w = World::new();
    let (kept, gone) = (w.transcript("kept"), w.transcript("gone"));
    w.session(A, 0, "kiln-1");
    w.session(B, 1, "kiln-1");
    w.name(A, &kept);
    w.name(B, &gone);
    say(&kept, "m1", 10, 1);
    w.end(A, 20);
    w.end(B, 20);
    let mut counter = UsageCounter::default();
    w.record(&mut counter, 30);
    w.record(&mut counter, 31);
    assert!(!record_path(&w.ws, B).exists());
    fs::remove_file(&kept).unwrap();
    let total = w.total("kiln-1");
    assert_eq!((out(&total), total.sessions, total.unrecorded), (1, 2, 1));
}

#[test]
fn a_shorter_transcript_never_lowers_a_record() {
    let mut w = World::new();
    let t = w.transcript("t");
    w.session(A, 0, "kiln-1");
    w.name(A, &t);
    say(&t, "m1", 10, 5);
    say(&t, "m2", 11, 5);
    w.record(&mut UsageCounter::default(), 12);
    fs::write(&t, "").unwrap();
    say(&t, "m3", 13, 1);
    w.record(&mut UsageCounter::default(), 14);
    assert_eq!(w.read(A)["models"]["claude-opus-5-6"]["output"], 10);
}

#[test]
fn sessions_without_a_record_get_one_a_call() {
    let mut w = World::new();
    for (i, id) in [A, B].into_iter().enumerate() {
        let t = w.transcript(id);
        w.session(id, i64::try_from(i).unwrap(), "kiln-1");
        w.name(id, &t);
        say(&t, id, 10, 1);
        w.end(id, 20);
    }
    let mut counter = UsageCounter::default();
    let written = |w: &World| [A, B].map(|id| record_path(&w.ws, id).exists());
    w.record(&mut counter, 30);
    assert_eq!(written(&w), [true, false]);
    w.record(&mut counter, 31);
    assert_eq!(written(&w), [true, true]);
}

#[test]
fn a_broken_record_is_left_alone_and_not_recorded() {
    for text in ["nonsense", r#"{"v":2,"ticket":"kiln-1","models":{}}"#] {
        let mut w = World::new();
        let t = w.transcript("t");
        w.session(A, 0, "kiln-1");
        w.name(A, &t);
        say(&t, "m1", 10, 1);
        fs::create_dir_all(w.ws.usage_dir()).unwrap();
        fs::write(record_path(&w.ws, A), text).unwrap();
        w.record(&mut UsageCounter::default(), 11);
        assert_eq!(fs::read_to_string(record_path(&w.ws, A)).unwrap(), text);
        let total = w.total("kiln-1");
        assert_eq!((total.sessions, total.unrecorded), (1, 1));
    }
}

/// At `w.session(A, 0, "kiln-1");`: A shell Session is not a Claude Session.
#[test]
fn an_older_workspace_and_another_computers_record() {
    let mut w = World::new();
    assert!(!w.ws.usage_dir().exists());
    assert_eq!(w.total("kiln-1"), TicketTotal::default());
    w.session(A, 0, "kiln-1");
    assert_eq!(w.total("kiln-1"), TicketTotal::default());
    write_record(&w.ws, B, Some("kiln-1"), Some(&ModelTokens::new()), at(1)).unwrap();
    let total = w.total("kiln-1");
    assert_eq!((total.sessions, total.unrecorded), (1, 0));
    assert!(Workspace::open(w.ws.root()).is_ok());
}

#[test]
fn a_sync_conflict_copy_does_not_count_again() {
    let w = World::new();
    let models = ModelTokens::from([(
        "m".to_owned(),
        Tokens {
            output: 3,
            ..Tokens::default()
        },
    )]);
    write_record(&w.ws, B, Some("kiln-1"), Some(&models), at(1)).unwrap();
    let copy = w.ws.usage_dir().join(format!("{B} (conflict).json"));
    fs::copy(record_path(&w.ws, B), copy).unwrap();
    let total = w.total("kiln-1");
    assert_eq!((out(&total), total.sessions), (3, 1));
}

#[test]
fn a_line_flushed_after_the_ended_record_is_counted() {
    let mut w = World::new();
    let t = w.transcript("t");
    w.session(A, 0, "kiln-1");
    w.name(A, &t);
    say(&t, "m1", 10, 1);
    w.end(A, 20);
    let mut counter = UsageCounter::default();
    w.record(&mut counter, 21);
    say(&t, "m2", 19, 2);
    let file = fs::OpenOptions::new().append(true).open(&t).unwrap();
    file.set_modified(at(22).into()).unwrap();
    assert_eq!(out(&w.total("kiln-1")), 3);
    w.record(&mut counter, 23);
    assert_eq!(w.read(A)["models"]["claude-opus-5-6"]["output"], 3);
}
