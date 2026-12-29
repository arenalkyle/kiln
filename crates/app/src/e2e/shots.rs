//! Screenshots of the views with content, over sample data in temp dirs. Everything a picture
//! shows is fixed (IDs, commit dates, terminal output), so that it can be compared.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;

use gpui::{MouseMoveEvent, Pixels, PlatformInput, Point, point, px};
use gpui_component::{Theme, ThemeMode};
use kiln_core::Workspace;
use kiln_core::cards::{Card, CardKind, CardOption, CardStore};
use kiln_core::events::{KilnEvent, append_line, kiln_line};
use kiln_core::layout::TabSpec;
use kiln_core::session::{Binding, workspace_key_of};
use kiln_core::terminal::TerminalId;
use kiln_core::terminal::colors::Palette;
use kiln_core::time::OffsetDateTime;
use kiln_core::time::format_description::well_known::Rfc3339;
use kiln_core::windows::MAIN_WINDOW;
use serde_json::json;

use super::Harness;
use super::scroll::{down, up};
use crate::terminal_area::TerminalArea;

/// A folder for a shell to sit in. Its name is drawn (the Session bar), so off Windows
/// it is the same on every machine rather than under the checkout.
///
/// At `let root = if cfg!(windows)`: Absolute, as agents name files; `PUBLIC` has no user's name in
/// it. One root for each account: git refuses a folder another account made ("dubious ownership").
///
/// At `let _ = fs::remove_dir_all(&dir);`: Git's object files are read-only, which Windows will not
/// remove; a rerun reuses them.
pub(super) fn fixture(name: &str) -> PathBuf {
    let root = if cfg!(windows) {
        let public = std::env::var_os("PUBLIC").unwrap_or_else(|| r"C:\Users\Public".into());
        let profile = std::env::var_os("USERPROFILE").expect("USERPROFILE");
        PathBuf::from(public).join(account_root(&profile))
    } else {
        PathBuf::from("/tmp/kiln-shots")
    };
    lock_fixture(&root, name);
    let dir = root.join(name);
    if let Err(e) = fs::remove_dir_all(&dir)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        // Shown when the test fails: the folder is shared by every account on the machine.
        eprintln!(
            "e2e: {} keeps files of an earlier run (a program still running there, or another \
             account's files): {e}",
            dir.display()
        );
    }
    fs::create_dir_all(&dir).expect("fixture dir");
    dir
}

/// The Windows root of the account whose profile folder is `profile`: a number made from it, as
/// the name is drawn and must not tell who ran the test.
fn account_root(profile: &OsStr) -> String {
    let mut hasher = DefaultHasher::new();
    profile.hash(&mut hasher);
    format!("kiln-shots-{:08x}", hasher.finish() as u32)
}

#[test]
fn each_account_has_its_own_root_without_its_name() {
    let one = account_root(OsStr::new(r"C:\Users\one"));
    assert_eq!(one, account_root(OsStr::new(r"C:\Users\one")));
    assert_ne!(one, account_root(OsStr::new(r"C:\Users\two")));
    let number = one.strip_prefix("kiln-shots-").expect("prefix");
    assert!(number.len() == 8 && number.chars().all(|c| c.is_ascii_hexdigit()));
}

/// Two runs on one machine (two CI jobs on one runner) would remove each other's folder: each
/// holds an exclusive lock beside it until its process exits.
fn lock_fixture(root: &Path, name: &str) {
    static HELD: Mutex<BTreeMap<String, File>> = Mutex::new(BTreeMap::new());
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    if held.contains_key(name) {
        return;
    }
    fs::create_dir_all(root).expect("shots dir");
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join(format!("{name}.lock")))
        .expect("lock file");
    file.lock().expect("fixture lock");
    held.insert(name.to_owned(), file);
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().expect("parent")).expect("folder");
    fs::write(path, text).expect("sample file");
}

/// Git with a fixed identity and date and no user configuration, so that hashes never change.
pub(super) fn git(repo: &Path, args: &[&str]) {
    let none = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let mut cmd = Command::new("git");
    // Inherited from a git hook, these would point the command at that repository, not `repo`.
    for var in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_COMMON_DIR",
        "GIT_PREFIX",
        "GIT_CEILING_DIRECTORIES",
        "GIT_NAMESPACE",
    ] {
        cmd.env_remove(var);
    }
    let out = cmd
        .args(["-c", "core.autocrlf=false", "-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(repo)
        .env("GIT_CONFIG_GLOBAL", none)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Sample")
        .env("GIT_AUTHOR_EMAIL", "sample@example.com")
        .env("GIT_COMMITTER_NAME", "Sample")
        .env("GIT_COMMITTER_EMAIL", "sample@example.com")
        .env("GIT_AUTHOR_DATE", "2026-01-05T12:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-01-05T12:00:00Z")
        .output()
        .expect("git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

const MAIN_RS: &str = r#"use std::time::Duration;

/// Attempts before a sign-in is refused.
const LIMIT: u32 = 3;

fn main() {
    let wait = Duration::from_secs(30);
    for attempt in 1..=LIMIT {
        if sign_in().is_ok() {
            return;
        }
        println!("attempt {attempt} of {LIMIT} failed");
        std::thread::sleep(wait);
    }
}

fn sign_in() -> Result<(), String> {
    Err("wrong password".into())
}
"#;

const README: &str = "# Shop

A small storefront. Run it with `cargo run`.

## Next

- [x] Limit sign-in attempts
- [ ] Back off between attempts
- [ ] Say when to try again

| Setting | Default |
| ------- | ------- |
| Limit   | 3       |
| Wait    | 30 s    |
";

/// A repository on a branch with two commits and three uncommitted files.
pub(super) fn sample_repo(dir: &Path) {
    write(&dir.join("src/main.rs"), MAIN_RS);
    write(&dir.join("README.md"), README);
    git(dir, &["init", "-q", "-b", "main"]);
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "Start the shop"]);
    git(dir, &["checkout", "-q", "-b", "sign-in-limit"]);
    write(&dir.join("src/limit.rs"), "pub const LIMIT: u32 = 3;\n");
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "Add the attempt limit"]);
    write(&dir.join("CHANGELOG.md"), "# Changes\n\n- Attempt limit\n");
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "Note it in the changelog"]);

    let edited = MAIN_RS
        .replace("const LIMIT: u32 = 3;", "const LIMIT: u32 = 5;")
        .replace(
            "std::thread::sleep(wait);",
            "std::thread::sleep(wait * attempt);",
        );
    write(&dir.join("src/main.rs"), &edited);
    write(
        &dir.join("README.md"),
        &README.replace("- [ ] Back off", "- [x] Back off"),
    );
    write(
        &dir.join("src/backoff.rs"),
        "pub fn backoff(attempt: u32) -> u64 {\n    30 * u64::from(attempt)\n}\n",
    );
}

impl Harness {
    pub(super) fn area(&mut self) -> gpui::Entity<TerminalArea> {
        self.view
            .read_with(&self.cx, |v, _| v.terminals().cloned())
            .expect("terminal area")
    }

    /// A tab whose "shell" prints `lines` and then waits, in `cwd`.
    ///
    /// At `let echo: String = lines`: `echo.` is an empty line; a bare `>` would redirect.
    pub(super) fn fake_shell(&mut self, cwd: &Path, lines: &[&str]) -> TerminalId {
        let (program, args) = if cfg!(windows) {
            let echo: String = lines
                .iter()
                .map(|l| format!("echo.{}&", l.replace('>', "^>")))
                .collect();
            let script = format!("{echo}ping -n 600 127.0.0.1 >nul");
            ("cmd", vec!["/q".to_owned(), "/c".to_owned(), script])
        } else {
            let echo: String = lines.iter().map(|l| format!("echo '{l}'; ")).collect();
            let script = format!("{echo}exec sleep 600");
            ("/bin/sh", vec!["-c".to_owned(), script])
        };
        let spec = TabSpec {
            title: "claude".to_owned(),
            program: Some(program.to_owned()),
            args,
            cwd: Some(cwd.to_path_buf()),
            doc: None,
            diff: None,
            file: None,
            graph: None,
        };
        let area = self.area();
        let id = self
            .cx
            .update(|cx| area.update(cx, |a, cx| a.open_tab(MAIN_WINDOW, spec, cx)))
            .expect("a tab");
        let last = *lines.last().expect("lines");
        self.wait_for("the terminal's output", |h| {
            area.read_with(&h.cx, |a, _| {
                a.terminal(id).is_some_and(|t| {
                    let snap = t.snapshot(false, &Palette::default());
                    snap.rows.iter().any(|r| {
                        let text: String = r.segs.iter().map(|s| s.text.as_str()).collect();
                        text.split_whitespace().eq(last.split_whitespace())
                    })
                })
            })
        });
        id
    }

    /// Makes `terminal` a Claude Session that edited `file`: its event log, as Kiln and the
    /// hook write it, once the app has read it.
    pub(super) fn fake_edit(&mut self, ws: &Workspace, terminal: TerminalId, file: &Path) {
        use kiln_core::events::{KilnEvent, append_line, kiln_line};
        let file = std::path::absolute(file).expect("absolute");
        let id = kiln_core::session::SessionId::generate().to_string();
        let now = kiln_core::time::OffsetDateTime::now_utc();
        let started = KilnEvent::SessionStarted {
            binding: kiln_core::session::Binding::Scratch,
            workspace: kiln_core::session::workspace_key_of(ws),
            cwd: ws.root().to_string_lossy().into_owned(),
            agent: "claude".to_owned(),
            branch: None,
            pid: Some(std::process::id()),
            resumed_from: None,
        };
        let attached = KilnEvent::TerminalAttached {
            terminal: terminal.0,
        };
        let edit = serde_json::json!({"v": 1, "ts": "2026-01-01T00:00:00Z", "session": id,
            "payload": {"hook_event_name": "PostToolUse", "tool_name": "Edit",
                "tool_input": {"file_path": file}}});
        let log = self.dirs.events_dir().join(format!("{id}.jsonl"));
        for line in [
            kiln_line(&id, now, &started),
            kiln_line(&id, now, &attached),
            format!("{edit}\n"),
        ] {
            append_line(&log, &line).expect("event log");
        }
    }

    /// Tickets on, with a few in the sidebar, and a few cards about them.
    ///
    /// At `card.created`: Half a minute past, so that the age shown holds while the test runs.
    fn seed_cards(&mut self, ws: &Workspace) {
        self.enable_tickets();
        let sidebar = self
            .view
            .read_with(&self.cx, |v, _| v.sidebar().cloned())
            .expect("sidebar");
        self.wait_for("the sidebar to load", |h| {
            sidebar.read_with(&h.cx, |s, _| s.loaded())
        });
        let titles = [
            "Limit sign-in attempts #auth !high",
            "Back off between attempts #auth",
            "Write the release notes !low",
        ];
        for (n, title) in titles.into_iter().enumerate() {
            self.cx
                .update(|cx| sidebar.update(cx, |s, cx| s.quick_create(title, false, cx)));
            self.wait_for("the new row", |h| {
                sidebar.read_with(&h.cx, |s, _| s.groups().todo.len() == n + 1 && !s.saving())
            });
        }
        let mut ids: Vec<String> = fs::read_dir(ws.tickets_dir())
            .expect("tickets")
            .filter_map(|e| {
                let path = e.ok()?.path();
                (path.extension()? == "md")
                    .then(|| path.file_stem()?.to_str().map(str::to_owned))?
            })
            .collect();
        ids.sort();

        let store = CardStore::new(self.dirs.cards_file());
        let key = workspace_key_of(ws);
        let card = |n: u8, kind, title: &str, ticket: &str, minutes: i64, body: &str| {
            let mut card = Card::new(kind, title, key.clone());
            card.id = format!("sample-card-{n}");
            card.ticket = Some(ticket.to_owned());
            card.created =
                OffsetDateTime::now_utc() - kiln_core::time::Duration::seconds(minutes * 60 + 30);
            card.body_md = body.to_owned();
            card
        };
        let options = |all: &[(&str, &str)]| {
            all.iter()
                .map(|(key, label)| CardOption {
                    key: (*key).to_owned(),
                    label: (*label).to_owned(),
                    ..Default::default()
                })
                .collect::<Vec<_>>()
        };
        let mut drift = card(
            1,
            CardKind::Decision,
            "The Session is working on another Ticket",
            &ids[0],
            4,
            "It started on the sign-in limit and now edits the backoff.",
        );
        drift.options = options(&[("rebind", "Move it"), ("keep", "Keep it here")]);
        let mut finding = card(
            2,
            CardKind::Decision,
            "Review: the wait grows without a cap",
            &ids[1],
            12,
            "`src/main.rs` multiplies the wait by the attempt. Cap it at **5 minutes**.",
        );
        finding.options = options(&[("accept", "Accept"), ("dismiss", "Dismiss")]);
        let mut done = card(
            3,
            CardKind::Info,
            "Session finished: release notes",
            &ids[2],
            47,
            "Wrote the notes for 1.2.\n\n- Attempt limit\n- Clearer errors",
        );
        done.options = options(&[("dismiss", "Dismiss")]);
        for c in [drift, finding, done] {
            store.append_created(&c).expect("card");
        }
        let area = self.area();
        self.wait_for("the cards", |h| {
            area.read_with(&h.cx, |a, _| a.cards().len() == 3)
        });
        self.cx
            .update(|cx| area.update(cx, |a, cx| a.set_cards_open(true, cx)));
        self.settle();
    }
}

#[test]
fn cards_panel_with_cards() {
    let mut h = Harness::new("cards-panel");
    let ws = h.open_workspace();
    h.seed_cards(&ws);
    h.screenshot_pending("cards-panel");
    h.finish();
}

#[test]
fn light_theme() {
    let mut h = Harness::new("light-theme");
    let ws = h.open_workspace();
    h.seed_cards(&ws);
    h.update(|window, cx| Theme::change(ThemeMode::Light, Some(window), cx));
    h.settle();
    h.screenshot_pending("light-theme");
    h.finish();
}

/// At `let pass = |h: &mut Harness, millis: u64|`: The log is read on a timer of its own.
///
/// At `area.read_with(&h.cx, |a, _| a.terminal(terminal))`: The fake shell stands in for Claude
/// Code.
///
/// At `let cards_open = |h: &Harness| …`: The log and the card panel take each other's place.
#[test]
fn activity_feed_of_a_running_session() {
    let mut h = Harness::new("activity-feed");
    let ws = h.open_workspace();
    let repo = fixture("activity-feed").join("shop");
    sample_repo(&repo);
    let terminal = h.fake_shell(
        &repo,
        &[
            "> Limit sign-in attempts and back off between them",
            "",
            "I will read the sign-in loop first, then add the backoff.",
            "",
            "  Read   src/main.rs",
            "  Edit   src/main.rs",
            "  Write  src/backoff.rs",
            "  Bash   cargo test",
        ],
    );

    let session = "sample-session-1";
    let log = h.dirs.events_dir().join(format!("{session}.jsonl"));
    let cwd = repo.to_string_lossy().into_owned();
    let now = OffsetDateTime::now_utc();
    for event in [
        KilnEvent::SessionStarted {
            binding: Binding::Scratch,
            workspace: workspace_key_of(&ws),
            cwd: cwd.clone(),
            agent: "claude".to_owned(),
            branch: Some("sign-in-limit".to_owned()),
            pid: Some(std::process::id()),
            resumed_from: None,
        },
        KilnEvent::TerminalAttached {
            terminal: terminal.0,
        },
    ] {
        append_line(&log, &kiln_line(session, now, &event)).expect("event");
    }
    let file = |name: &str| json!({"file_path": repo.join(name).to_string_lossy()});
    let steps = [
        ("Read", file("src/main.rs")),
        ("Edit", file("src/main.rs")),
        ("Write", file("src/backoff.rs")),
        ("Bash", json!({"command": "cargo test"})),
    ];
    let ts = now.format(&Rfc3339).expect("time");
    for (tool, input) in steps {
        for event in ["PreToolUse", "PostToolUse"] {
            let line = json!({"v": 1, "ts": ts, "session": session, "payload": {
                "hook_event_name": event, "tool_name": tool, "tool_input": input,
            }});
            append_line(&log, &format!("{line}\n")).expect("event");
        }
    }
    let area = h.area();
    h.wait_for("the Session", |h| {
        area.read_with(&h.cx, |a, _| a.sessions().iter().any(|s| s.id == session))
    });
    let window = h
        .view
        .read_with(&h.cx, |v, _| v.main_window().cloned())
        .expect("main window");
    let (feed, ticker) = window.read_with(&h.cx, |w, _| (w.feed().clone(), w.ticker().clone()));
    let is_open = |h: &Harness| feed.read_with(&h.cx, |f, _| f.is_open());
    let pass = |h: &mut Harness, millis: u64| {
        for _ in 0..millis / 100 {
            h.cx.advance_clock(Duration::from_millis(100));
            h.settle();
        }
    };
    pass(&mut h, 2000);
    assert!(!is_open(&h), "closed at first");
    let line = json!({"v": 1, "ts": ts, "session": session, "payload": {
        "hook_event_name": "PostToolUse", "tool_name": "Read", "tool_input": file("Cargo.toml"),
    }});
    append_line(&log, &format!("{line}\n")).expect("event");
    pass(&mut h, 1000);
    assert!(!is_open(&h), "a new step does not bring it up");

    area.read_with(&h.cx, |a, _| a.terminal(terminal))
        .expect("the terminal")
        .set_claude_seen(true);
    feed.update(&mut h.cx, |_, cx| cx.notify());
    pass(&mut h, 500);

    let button = ticker
        .read_with(&h.cx, |t, _| t.painted("activity"))
        .expect("the Activity button");
    let press = |h: &mut Harness| {
        down(h, button.center());
        up(h, button.center());
        h.settle();
    };
    press(&mut h);
    assert!(is_open(&h), "the button opens it");
    pass(&mut h, 1000);
    h.screenshot_pending("activity-feed");
    h.focus_app();
    press(&mut h);
    assert!(!is_open(&h), "a second press closes it");
    press(&mut h);
    h.press("escape");
    assert!(!is_open(&h), "Esc closes it");

    let cards_open = |h: &Harness| area.read_with(&h.cx, |a, _| a.cards_open());
    press(&mut h);
    h.cx.update(|cx| area.update(cx, |a, cx| a.set_cards_open(true, cx)));
    h.settle();
    assert!(!is_open(&h), "the card panel closes the log");
    press(&mut h);
    assert!(
        is_open(&h) && !cards_open(&h),
        "the log closes the card panel"
    );
    press(&mut h);

    press(&mut h);
    pass(&mut h, 7000);
    assert!(is_open(&h), "still up short of 8 s");
    pass(&mut h, 2000);
    assert!(!is_open(&h), "it goes away by itself");

    press(&mut h);
    pass(&mut h, 500);
    let strip = ticker
        .read_with(&h.cx, |t, _| t.painted("strip"))
        .expect("the strip");
    let over = point(strip.right() - px(60.0), strip.top() - px(30.0));
    hover(&mut h, over);
    pass(&mut h, 10_000);
    assert!(is_open(&h), "the pointer keeps it");
    hover(&mut h, point(px(10.0), px(10.0)));
    pass(&mut h, 9000);
    assert!(!is_open(&h), "and it goes 8 s after the pointer left");

    press(&mut h);
    h.fake_shell(&repo, &["another terminal"]);
    h.settle();
    assert!(!is_open(&h), "another terminal takes the focus");
    h.finish();
}

fn hover(h: &mut Harness, position: Point<Pixels>) {
    h.update(|window, cx| {
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position,
                ..MouseMoveEvent::default()
            }),
            cx,
        );
    });
    h.settle();
}

#[test]
fn diff_sidebar_with_changes() {
    let mut h = Harness::new("diff-sidebar");
    let ws = h.open_workspace();
    let repo = fixture("diff-sidebar").join("shop");
    sample_repo(&repo);
    let shell = h.fake_shell(
        &repo,
        &[
            "$ git status --short",
            " M README.md",
            " M src/main.rs",
            "?? src/backoff.rs",
        ],
    );
    h.fake_edit(&ws, shell, &repo.join("src/main.rs"));

    let view = h.view.clone();
    h.cx.update(|cx| view.update(cx, |v, cx| v.set_diff_panel_collapsed(false, cx)));
    let panel = view
        .read_with(&h.cx, |v, _| v.diff_panel().cloned())
        .expect("diff sidebar");
    h.wait_for("the changes", |h| {
        panel.read_with(&h.cx, |p, _| {
            p.repos()
                .iter()
                .any(|r| r.files.len() == 3 && r.commits.len() == 2)
        })
    });
    let root = panel.read_with(&h.cx, |p, _| p.repos()[0].root.clone());
    h.cx.update(|cx| panel.update(cx, |p, cx| p.toggle_file(&root, "src/main.rs", cx)));
    h.wait_for("the patch", |h| {
        panel.read_with(&h.cx, |p, _| {
            p.is_unfolded() && p.repos()[0].patches.contains_key("src/main.rs")
        })
    });
    h.screenshot_pending("diff-sidebar");
    h.finish();
}

/// At `let source = h.root.join("shop/src/main.rs");`: Relative, as the File tab's header shows the
/// path it was given.
#[test]
fn file_tabs_edit_and_preview() {
    let mut h = Harness::new("file-tabs");
    h.open_workspace();
    let source = h.root.join("shop/src/main.rs");
    let readme = h.root.join("shop/README.md");
    write(&source, MAIN_RS);
    write(&readme, README);
    let area = h.area();
    let open = |h: &mut Harness, path: &Path| {
        h.cx.update(|cx| area.update(cx, |a, cx| a.open_file(path, cx)))
            .expect("File tab");
        h.settle();
        let view = area
            .read_with(&h.cx, |a, _| {
                a.file_view(a.active_terminal(MAIN_WINDOW)?).cloned()
            })
            .expect("file view");
        h.wait_for("the file", |h| {
            view.read_with(&h.cx, |v, cx| v.text(cx).is_some())
        });
        view
    };
    open(&mut h, &source);
    h.screenshot_pending("file-editor");
    open(&mut h, &readme);
    h.screenshot_pending("file-preview");
    h.finish();
}

#[test]
fn todo() {
    let mut h = Harness::new("todo");
    let ws = h.open_workspace();
    write(
        &kiln_core::todo::path(&ws),
        "# Todo\n\n## High\n\n- [ ] Cap the backoff at five minutes\n\n## Normal\n\n\
         - [ ] Say when to try again\n- [ ] Write the release notes for 1.2 and link the \
         changelog\n\n## Low\n\n- [ ] Tidy the sign-in tests\n\n## Done\n\n\
         - [x] Limit sign-in attempts\n",
    );
    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.set_todo_open(true, window, cx)));
    let panel = view
        .read_with(&h.cx, |v, _| v.todo_panel().cloned())
        .expect("todo panel");
    h.wait_for("the list", |h| {
        panel.read_with(&h.cx, |p, _| p.open_count() == 4)
    });
    h.screenshot_pending("todo");
    h.finish();
}

/// One card alone in the panel, pictured in both themes.
///
/// At `h.press(if key == "1" { "1" } else { "2" });`: By key, so that the answered card stays in
/// the panel.
fn card_shots(name: &str, card: impl FnOnce(&Workspace) -> Card, answer: Option<&str>) {
    let mut h = Harness::new(name);
    let ws = h.open_workspace();
    let card = card(&ws);
    let id = card.id.clone();
    CardStore::new(h.dirs.cards_file())
        .append_created(&card)
        .expect("card");
    let area = h.area();
    h.wait_for("the card", |h| {
        area.read_with(&h.cx, |a, _| a.cards().len() == 1)
    });
    h.cx.update(|cx| area.update(cx, |a, cx| a.set_cards_open(true, cx)));
    h.settle();
    if let Some(key) = answer {
        h.press(if key == "1" { "1" } else { "2" });
        h.press("enter");
        h.wait_for("the answer", |h| {
            area.read_with(&h.cx, |a, _| {
                a.cards().iter().any(|c| c.id == id && !c.is_open())
                    && a.delivery_view(&id).is_some()
            })
        });
    }
    h.screenshot_pending(name);
    h.update(|window, cx| Theme::change(ThemeMode::Light, Some(window), cx));
    h.settle();
    h.screenshot_pending(&format!("{name}-light"));
    h.finish();
}

fn question(ws: &Workspace) -> Card {
    super::cards::agent_card(ws, "sample-card-agent", "Add the backoff now?", 5)
}

#[test]
fn decision_card_of_an_agent() {
    card_shots("card-agent", question, None);
}

#[test]
fn decision_card_of_a_finding() {
    let finding = |ws: &Workspace| {
        let mut card = Card::new(
            CardKind::Decision,
            "Fix this high finding in src/main.rs?",
            workspace_key_of(ws),
        );
        card.id = "sample-card-finding".to_owned();
        card.created = OffsetDateTime::now_utc() - kiln_core::time::Duration::seconds(750);
        card.answer = Some("The wait grows without a cap.".to_owned());
        card.body_md = "`src/main.rs` multiplies the wait by the attempt.".to_owned();
        let option = |key: &str, label: &str, gives: &str, gets: &str| CardOption {
            key: key.to_owned(),
            label: label.to_owned(),
            gives: Some(gives.to_owned()),
            gets: Some(gets.to_owned()),
            recommended: key == "accept",
            ..Default::default()
        };
        card.options = vec![
            option(
                "accept",
                "Fix it",
                "a little of the agent's time",
                "a capped wait",
            ),
            option("dismiss", "Dismiss", "the cap", "no more work now"),
        ];
        card
    };
    card_shots("card-finding", finding, None);
}

#[test]
fn decision_card_answered() {
    card_shots("card-resolved", question, Some("2"));
}
