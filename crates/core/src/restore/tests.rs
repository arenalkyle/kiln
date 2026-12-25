#![allow(clippy::unwrap_used)]

use std::process::{Command, Stdio};

use super::*;
use crate::events::{append_line, format_ts, kiln_line};

fn now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap()
}

fn shell(cwd: &Path) -> SavedTab {
    SavedTab {
        kind: TabKind::Shell,
        cwd: cwd.to_path_buf(),
        session: None,
        binding: None,
        number: None,
        account: None,
    }
}

fn claude(cwd: &Path, session: &str) -> SavedTab {
    SavedTab {
        kind: TabKind::Claude,
        cwd: cwd.to_path_buf(),
        session: Some(session.into()),
        binding: Some(Binding::Ticket("kiln-3".into())),
        number: None,
        account: None,
    }
}

fn pane(tabs: Vec<SavedTab>, active: usize) -> Node {
    Node::Pane { tabs, active }
}

fn split(axis: Axis, ratio: f32, first: Node, second: Node) -> Node {
    Node::Split {
        axis,
        ratio,
        first: Box::new(first),
        second: Box::new(second),
    }
}

fn main_window(tree: Node) -> SavedWindow {
    SavedWindow {
        kind: WindowKind::Main,
        tree,
    }
}

fn detached(tree: Node) -> SavedWindow {
    SavedWindow {
        kind: WindowKind::Detached,
        tree,
    }
}

/// Three windows with nested splits; every tab has a folder of its own under `root`.
fn three_windows(root: &Path) -> Vec<SavedWindow> {
    let tab = |n: usize| {
        let dir = root.join(n.to_string());
        fs::create_dir_all(&dir).unwrap();
        shell(&dir)
    };
    vec![
        main_window(split(
            Axis::Row,
            0.3,
            split(
                Axis::Column,
                0.6,
                pane(vec![tab(0), tab(1), tab(2)], 1),
                pane(vec![tab(3)], 0),
            ),
            split(
                Axis::Column,
                0.7,
                pane(vec![tab(4)], 0),
                split(
                    Axis::Row,
                    0.2,
                    pane(vec![tab(5)], 0),
                    pane(vec![tab(6), tab(7)], 1),
                ),
            ),
        )),
        detached(pane(vec![tab(8)], 0)),
        detached(split(
            Axis::Row,
            0.5,
            pane(vec![tab(9)], 0),
            pane(vec![tab(10)], 0),
        )),
    ]
}

fn offer(windows: Vec<SavedWindow>) -> Offer {
    let file = RestoreFile {
        version: RESTORE_VERSION,
        pid: 1,
        saved_at: now().format(&Rfc3339).unwrap(),
        windows,
    };
    Offer::build(&Dirs::new("unused", "unused"), file, &HashSet::new(), now())
}

fn put(node: &mut Node, step: &Step, tab: &SavedTab, tabs: &[&SavedTab]) -> bool {
    let target = match step.place {
        Place::SplitOf { item, .. } | Place::TabOf { item } => tabs[item],
        Place::First => return false,
    };
    match node {
        Node::Split { first, second, .. } => {
            put(first, step, tab, tabs) || put(second, step, tab, tabs)
        }
        Node::Pane {
            tabs: here, active, ..
        } if here.contains(target) => {
            match step.place {
                Place::SplitOf {
                    axis,
                    ratio,
                    before,
                    ..
                } => {
                    let mut first = node.clone();
                    let mut second = pane(vec![tab.clone()], 0);
                    if before {
                        std::mem::swap(&mut first, &mut second);
                    }
                    *node = split(axis, ratio, first, second);
                }
                _ => {
                    here.push(tab.clone());
                    if step.active {
                        *active = here.len() - 1;
                    }
                }
            }
            true
        }
        Node::Pane { .. } => false,
    }
}

fn rebuild(offer: &Offer, chosen: &BTreeSet<usize>) -> Vec<Node> {
    let tabs = offer.file.tabs();
    let mut windows: Vec<Node> = Vec::new();
    for step in plan(offer, chosen) {
        let tab = tabs[step.item];
        if step.place == Place::First {
            assert_eq!(step.window, windows.len());
            windows.push(pane(vec![tab.clone()], 0));
        } else {
            assert!(
                put(&mut windows[step.window], &step, tab, &tabs),
                "{step:?}"
            );
        }
    }
    windows
}

#[test]
fn a_saved_tree_of_three_windows_comes_back_through_plan() {
    let root = tempfile::tempdir().unwrap();
    let windows = three_windows(root.path());
    let offer = offer(windows.clone());
    let all: BTreeSet<usize> = (0..offer.items.len()).collect();
    let trees: Vec<Node> = windows.into_iter().map(|w| w.tree).collect();
    assert_eq!(rebuild(&offer, &all), trees);
}

#[test]
fn panes_and_windows_with_nothing_chosen_vanish() {
    let root = tempfile::tempdir().unwrap();
    let offer = offer(three_windows(root.path()));
    let tabs = offer.file.tabs();
    let t = |i: usize| tabs[i].clone();
    let got = rebuild(&offer, &BTreeSet::from([2, 7, 10]));
    assert_eq!(
        got,
        [
            split(Axis::Row, 0.3, pane(vec![t(2)], 0), pane(vec![t(7)], 0)),
            pane(vec![t(10)], 0),
        ]
    );
    let steps = plan(&offer, &BTreeSet::from([8]));
    assert_eq!((steps.len(), steps[0].window), (1, 0));
    assert!(plan(&offer, &BTreeSet::new()).is_empty());
}

#[test]
fn a_layout_is_saved_without_its_other_tabs() {
    use crate::layout::{Layout, PaneId, Tab, TabSpec};
    use crate::terminal::TerminalId;
    let tab = |n: u64| Tab {
        terminal: TerminalId(n),
        spec: TabSpec::default(),
    };
    let mut layout = Layout::new();
    layout.add_tab(PaneId(1), tab(1));
    layout.add_tab(PaneId(1), tab(2));
    let right = layout.split(PaneId(1), Axis::Row, tab(3)).unwrap();
    let keep = |t: &Tab| (t.terminal.0 != 3).then(|| shell(Path::new(&t.terminal.0.to_string())));
    let saved = saved_tree(layout.root(), &keep).unwrap();
    assert_eq!(
        saved,
        pane(vec![shell(Path::new("1")), shell(Path::new("2"))], 1)
    );
    assert!(layout.pane(right).is_some());
    assert_eq!(saved_tree(layout.root(), &|_| None), None);
}

fn alive_100(pid: u32) -> bool {
    pid == 100
}

fn nobody(_: u32) -> bool {
    false
}

fn dirs() -> (tempfile::TempDir, Dirs) {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
    (tmp, dirs)
}

fn one_shell(name: &str) -> Vec<SavedWindow> {
    vec![main_window(pane(vec![shell(Path::new(name))], 0))]
}

fn offered(start: Start) -> Option<Vec<SavedWindow>> {
    match start {
        Start::Owned(file) => file.map(|f| f.windows),
        Start::Held => panic!("held"),
    }
}

/// At `let third = RestoreStore::with_process(&dirs, …`: A run without terminals keeps the offer.
///
/// At `let reused = RestoreStore::with_process(&dirs, …`: A reused process ID is a dead run too.
#[test]
fn a_dead_runs_record_becomes_the_offer_and_stays_until_dismissed() {
    let (_tmp, dirs) = dirs();
    let first = RestoreStore::with_process(&dirs, 100, nobody);
    assert_eq!(offered(first.start(now()).unwrap()), None);
    assert!(first.save(one_shell("a"), now()).unwrap());
    let second = RestoreStore::with_process(&dirs, 200, nobody);
    assert_eq!(offered(second.start(now()).unwrap()), Some(one_shell("a")));
    let third = RestoreStore::with_process(&dirs, 300, nobody);
    assert_eq!(offered(third.start(now()).unwrap()), Some(one_shell("a")));
    assert!(third.save(one_shell("b"), now()).unwrap());
    let reused = RestoreStore::with_process(&dirs, 300, nobody);
    assert_eq!(offered(reused.start(now()).unwrap()), Some(one_shell("b")));
    reused.dismiss().unwrap();
    reused.dismiss().unwrap();
    assert_eq!(offered(reused.start(now()).unwrap()), None);
}

/// At `let second = RestoreStore::with_process(&dirs, …`: Once the first is gone its record is kept
/// before the second writes.
#[test]
fn a_second_process_neither_writes_nor_offers_while_the_first_lives() {
    let (_tmp, dirs) = dirs();
    let first = RestoreStore::with_process(&dirs, 100, nobody);
    first.start(now()).unwrap();
    first.save(one_shell("a"), now()).unwrap();
    let second = RestoreStore::with_process(&dirs, 200, alive_100);
    assert_eq!(second.start(now()).unwrap(), Start::Held);
    assert!(!second.save(one_shell("b"), now()).unwrap());
    assert_eq!(read(&dirs.restore_file()).unwrap().windows, one_shell("a"));
    let second = RestoreStore::with_process(&dirs, 200, nobody);
    assert!(second.save(one_shell("b"), now()).unwrap());
    assert_eq!(
        read(&dirs.restore_last_file()).unwrap().windows,
        one_shell("a")
    );
}

/// At `fs::write(dirs.restore_file(), …`: A newer version's file is still its living owner's.
#[test]
fn the_file_round_trips_and_unknown_or_broken_files_offer_nothing() {
    let (_tmp, dirs) = dirs();
    let store = RestoreStore::with_process(&dirs, 100, alive_100);
    let root = tempfile::tempdir().unwrap();
    let mut windows = three_windows(root.path());
    windows.push(detached(pane(vec![claude(root.path(), "abc")], 0)));
    store.save(windows.clone(), now()).unwrap();
    assert_eq!(read(&dirs.restore_file()).unwrap().windows, windows);

    for bad in [r#"{"version":2,"pid":5,"saved_at":"","windows":[]}"#, "{"] {
        fs::write(dirs.restore_file(), bad).unwrap();
        fs::write(dirs.restore_last_file(), bad).unwrap();
        let next = RestoreStore::with_process(&dirs, 200, nobody);
        assert_eq!(offered(next.start(now()).unwrap()), None, "{bad}");
    }
    fs::write(dirs.restore_file(), r#"{"version":2,"pid":100}"#).unwrap();
    let other = RestoreStore::with_process(&dirs, 200, alive_100);
    assert_eq!(other.start(now()).unwrap(), Start::Held);
}

#[test]
fn only_this_program_is_a_living_kiln() {
    assert!(is_living_kiln(std::process::id()));
    let (program, args): (&str, &[&str]) = if cfg!(windows) {
        ("cmd.exe", &["/c", "pause"])
    } else {
        ("sleep", &["30"])
    };
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let other = is_living_kiln(child.id());
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(!other);
}

fn started(dirs: &Dirs, id: &str, cwd: &Path, agent: &str) {
    let event = KilnEvent::SessionStarted {
        binding: Binding::Scratch,
        workspace: "w".into(),
        cwd: cwd.to_string_lossy().into_owned(),
        agent: agent.into(),
        branch: None,
        pid: None,
        resumed_from: None,
    };
    append_line(
        &dirs.events_dir().join(format!("{id}.jsonl")),
        &kiln_line(id, now() - Duration::hours(3), &event),
    )
    .unwrap();
}

fn hook(dirs: &Dirs, id: &str, ago: i64, extra: Value) {
    let mut payload = serde_json::json!({"hook_event_name": "Stop"});
    for (k, v) in extra.as_object().unwrap() {
        payload[k] = v.clone();
    }
    let line = serde_json::json!({
        "v": 1, "ts": format_ts(now() - Duration::minutes(ago)), "session": id, "payload": payload,
    });
    append_line(
        &dirs.events_dir().join(format!("{id}.jsonl")),
        &format!("{line}\n"),
    )
    .unwrap();
}

fn turn(dirs: &Dirs, id: &str, ago: i64, conversation: &str, transcript: &Path) {
    hook(
        dirs,
        id,
        ago,
        serde_json::json!({"session_id": conversation, "transcript_path": transcript}),
    );
}

/// At `let all = (0..offer.items.len()).collect();`: Items that cannot come back are left out even
/// when chosen.
#[test]
fn the_offer_names_the_last_conversation_and_why_an_item_cannot_come_back() {
    let (tmp, dirs) = dirs();
    let cwd = tmp.path().to_path_buf();
    let transcript = cwd.join("t.jsonl");
    fs::write(
        &transcript,
        concat!(
            r#"{"type":"assistant","timestamp":"2026-12-01T00:00:00Z","message":{"usage":{"input_tokens":1,"output_tokens":1}}}"#,
            "\n",
            r#"{"type":"assistant","timestamp":"2026-12-01T00:01:00Z","message":{"usage":{"input_tokens":10,"output_tokens":5,"cache_read_input_tokens":100,"cache_creation_input_tokens":20}}}"#,
            "\n",
        ),
    )
    .unwrap();
    let gone = cwd.join("nowhere");

    started(&dirs, "cleared", &cwd, "claude --x");
    turn(&dirs, "cleared", 90, "old", &gone);
    turn(&dirs, "cleared", 80, "new-1", &transcript);
    hook(
        &dirs,
        "cleared",
        70,
        serde_json::json!({"session_id": "sub", "agent_id": "a"}),
    );
    started(&dirs, "twice", &cwd, "claude");
    turn(&dirs, "twice", 5, "new-1", &transcript);
    started(&dirs, "open", &cwd, "claude");
    turn(&dirs, "open", 5, "open-1", &transcript);
    started(&dirs, "moved", &gone, "claude");
    turn(&dirs, "moved", 5, "c2", &transcript);
    started(&dirs, "lost", &cwd, "claude");
    turn(&dirs, "lost", 5, "c3", &gone);
    started(&dirs, "other", &cwd, "codex");
    started(&dirs, "evil", &cwd, "claude");
    turn(&dirs, "evil", 5, "a; rm", &transcript);

    let ids = [
        "cleared", "twice", "open", "moved", "lost", "other", "evil", "nolog",
    ];
    let mut tabs: Vec<SavedTab> = ids.iter().map(|id| claude(&cwd, id)).collect();
    tabs.push(shell(&cwd));
    tabs.push(shell(&gone));
    let file = RestoreFile {
        version: RESTORE_VERSION,
        pid: 1,
        saved_at: (now() - Duration::hours(2)).format(&Rfc3339).unwrap(),
        windows: vec![main_window(pane(tabs, 0))],
    };
    let offer = Offer::build(&dirs, file, &HashSet::from(["open-1".to_owned()]), now());
    let why: Vec<Option<Blocked>> = offer.items.iter().map(|i| i.blocked).collect();
    use Blocked::{AlreadyOpen, FolderGone, NotClaude, TranscriptGone};
    assert_eq!(
        why,
        [
            None,
            Some(AlreadyOpen),
            Some(AlreadyOpen),
            Some(FolderGone),
            Some(TranscriptGone),
            Some(NotClaude),
            Some(TranscriptGone),
            Some(TranscriptGone),
            None,
            Some(FolderGone),
        ]
    );
    let first = &offer.items[0];
    assert_eq!(first.conversation.as_deref(), Some("new-1"));
    assert_eq!(first.tokens, Some(135));
    assert_eq!(first.age, Some(Duration::minutes(80)));
    assert_eq!(first.cache, Some(CacheState::Expired));
    assert_eq!(offer.items[1].cache, Some(CacheState::Unknown));
    assert_eq!(offer.items[8].age, Some(Duration::hours(2)));
    let all = (0..offer.items.len()).collect();
    let placed: Vec<usize> = plan(&offer, &all).iter().map(|s| s.item).collect();
    assert_eq!(placed, [0, 8]);
}

#[test]
fn a_statusline_snapshot_decides_the_cache() {
    let warm = format!(
        r#"{{"payload":{{"prompt_cache":{{"expires_at":{}}}}}}}"#,
        now().unix_timestamp() + 120
    );
    let hours = Some(Duration::hours(2));
    assert_eq!(
        cache_state(Some(&warm), hours, now()),
        CacheState::Warm { minutes: 2 }
    );
    let cold = r#"{"payload":{"prompt_cache":{"warm":false}}}"#;
    assert_eq!(cache_state(Some(cold), None, now()), CacheState::Expired);
    assert_eq!(
        cache_state(Some(r#"{"payload":{}}"#), None, now()),
        CacheState::Unknown
    );
}

#[test]
fn a_resumed_session_without_a_hook_keeps_its_conversation() {
    let (tmp, dirs) = dirs();
    let transcript = tmp.path().join("t.jsonl");
    started(&dirs, "a1", tmp.path(), "claude");
    turn(&dirs, "a1", 9, "c-1", &transcript);
    turn(&dirs, "a1", 8, "c-2", &tmp.path().join("other.jsonl"));
    let event = KilnEvent::SessionStarted {
        binding: Binding::Scratch,
        workspace: "w".into(),
        cwd: tmp.path().to_string_lossy().into_owned(),
        agent: "claude".into(),
        branch: None,
        pid: None,
        resumed_from: Some("c-1".into()),
    };
    append_line(
        &dirs.events_dir().join("b2.jsonl"),
        &kiln_line("b2", now(), &event),
    )
    .unwrap();
    let found = conversation(&dirs, "b2");
    assert_eq!(found.id.as_deref(), Some("c-1"));
    assert_eq!(found.transcript, Some(transcript));
}

#[test]
fn the_last_usage_line_is_found_far_from_the_end() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("t.jsonl");
    let usage = r#"{"type":"assistant","timestamp":"2026-12-01T00:00:00Z","message":{"usage":{"input_tokens":7,"output_tokens":1}}}"#;
    let filler = "x".repeat(TAIL_BYTES as usize * 2);
    fs::write(&file, format!("{usage}\n{filler}\n")).unwrap();
    assert_eq!(last_tokens(&file), Some(8));
}

#[test]
fn what_is_kept_of_an_offer_keeps_its_place_in_the_tree() {
    let tab = |dir: &str| SavedTab {
        kind: TabKind::Shell,
        cwd: PathBuf::from(dir),
        session: None,
        binding: None,
        number: None,
        account: None,
    };
    let pane = |tabs, active| Node::Pane { tabs, active };
    let file = RestoreFile {
        version: RESTORE_VERSION,
        pid: 1,
        saved_at: String::new(),
        windows: vec![SavedWindow {
            kind: WindowKind::Main,
            tree: Node::Split {
                axis: Axis::Row,
                ratio: 0.3,
                first: Box::new(pane(vec![tab("a")], 0)),
                second: Box::new(pane(vec![tab("b"), tab("c")], 1)),
            },
        }],
    };
    let dir = tempfile::tempdir().unwrap();
    let dirs = Dirs::new(dir.path().join("c"), dir.path().join("d"));
    let offer = Offer::build(&dirs, file, &HashSet::new(), now());
    let rest = offer.only(&BTreeSet::from([2]));
    assert_eq!(rest.items.len(), 1);
    assert_eq!(rest.file.windows[0].tree, pane(vec![tab("c")], 0));
    assert!(offer.only(&BTreeSet::new()).file.windows.is_empty());
}

#[test]
fn claude_tabs_with_a_transcript_are_restorable() {
    let (tmp, dirs) = dirs();
    let cwd = tmp.path().to_path_buf();
    let transcript = cwd.join("t.jsonl");
    fs::write(&transcript, "{}\n").unwrap();
    started(&dirs, "kept", &cwd, "claude");
    turn(&dirs, "kept", 5, "c1", &transcript);
    started(&dirs, "lost", &cwd, "claude");
    turn(&dirs, "lost", 5, "c2", &cwd.join("gone.jsonl"));
    let tabs = vec![claude(&cwd, "kept"), claude(&cwd, "lost")];
    let file = RestoreFile {
        version: RESTORE_VERSION,
        pid: 1,
        saved_at: now().format(&Rfc3339).unwrap(),
        windows: vec![main_window(pane(tabs, 0))],
    };
    fs::create_dir_all(dirs.data_dir()).unwrap();
    fs::write(dirs.restore_file(), serde_json::to_string(&file).unwrap()).unwrap();
    assert_eq!(restorable(&dirs, now()), HashSet::from(["kept".to_owned()]));
}

#[test]
fn a_saved_tab_keeps_its_account() {
    let old: SavedTab = serde_json::from_str(r#"{"kind":"shell","cwd":"x"}"#).unwrap();
    assert_eq!(old.account, None);
    let text = serde_json::to_string(&old).unwrap();
    assert!(!text.contains("account"), "{text}");
    let tab = SavedTab {
        account: Some("work".into()),
        ..old
    };
    let text = serde_json::to_string(&tab).unwrap();
    assert!(text.contains(r#""account":"work""#), "{text}");
    assert_eq!(serde_json::from_str::<SavedTab>(&text).unwrap(), tab);
}
