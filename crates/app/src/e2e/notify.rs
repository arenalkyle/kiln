//! Desktop notifications through the real app with a fake notifier: what real terminals print,
//! hook events and Decision cards in, notices out. Nothing is ever shown on screen.

use std::sync::{Arc, Mutex};

use gpui::Entity;
use kiln_core::Settings;
use kiln_core::cards::{Card, CardKind, CardStore};
use kiln_core::events::append_line;
use kiln_core::terminal::{TerminalHandle, TerminalId};
use kiln_core::time::OffsetDateTime;
use kiln_core::time::format_description::well_known::Rfc3339;
use kiln_core::windows::{MAIN_WINDOW, WindowId};

use super::Harness;
use super::sessions::{active, area, fake_claude, hook_beside_this_test, wait_agent, wait_kind};
use crate::awake::{Awake, Holder};
use crate::notifier::{Desktop, Notice, Notifier};
use crate::session_bar::Launch;
use crate::sound::{Player, Sound, Speaker};
use crate::terminal_area::{DragSource, TerminalArea};

#[derive(Default)]
struct Fake {
    shown: Mutex<Vec<Notice>>,
    clicked: Mutex<Option<flume::Sender<Option<TerminalId>>>>,
}

impl Notifier for Fake {
    fn show(&self, notice: Notice, clicked: flume::Sender<Option<TerminalId>>) {
        self.shown.lock().expect("notices").push(notice);
        *self.clicked.lock().expect("sender") = Some(clicked);
    }
}

impl Fake {
    fn bodies(&self) -> Vec<String> {
        let shown = self.shown.lock().expect("notices");
        shown.iter().map(|n| n.body.clone()).collect()
    }
}

const DETACHED: WindowId = WindowId(1);
const PERMISSION: &str = "Claude needs your permission.";
const FINISHED: &str = "Claude finished its turn.";

#[derive(Default)]
struct Chimes(Mutex<Vec<Sound>>);

impl Player for Chimes {
    fn play(&self, sound: Sound) {
        self.0.lock().expect("sounds").push(sound);
    }
}

impl Chimes {
    fn played(&self) -> Vec<Sound> {
        self.0.lock().expect("sounds").clone()
    }
}

struct Setup {
    h: Harness,
    area: Entity<TerminalArea>,
    fake: Arc<Fake>,
    chimes: Arc<Chimes>,
}

fn setup(name: &str) -> Setup {
    let mut h = Harness::new(name);
    h.open_workspace();
    let fake = Arc::new(Fake::default());
    let desktop = Desktop(fake.clone());
    let chimes = Arc::new(Chimes::default());
    let speaker = Speaker(chimes.clone());
    h.cx.update(|cx| {
        cx.set_global(desktop);
        cx.set_global(speaker);
    });
    let area = area(&mut h);
    Setup {
        h,
        area,
        fake,
        chimes,
    }
}

impl Setup {
    fn new_tab(&mut self) -> (TerminalId, TerminalHandle) {
        let area = self.area.clone();
        self.h
            .cx
            .update(|cx| area.update(cx, |a, cx| a.new_tab(MAIN_WINDOW, cx)));
        self.h.settle();
        active(&mut self.h, &area)
    }

    fn set_active(&mut self, active: bool) {
        self.set_window(MAIN_WINDOW, active);
    }

    fn set_window(&mut self, window: WindowId, active: bool) {
        let area = self.area.clone();
        self.h
            .cx
            .update(|cx| area.update(cx, |a, _| a.set_window_active(window, active)));
    }

    /// Has the shell in `t` print the escape sequences `parts` (`\\u{1}` is ESC, `\\u{2}` is BEL), then
    /// waits until the app has read them.
    fn print(&mut self, t: &TerminalHandle, parts: &[&str]) {
        static MARK: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = MARK.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut line = String::new();
        for part in parts {
            line.push_str(&if cfg!(windows) {
                let text = part
                    .replace('\u{1}', "$([char]27)")
                    .replace('\u{2}', "$([char]7)");
                format!("[Console]::Write(\"{text}\"); Start-Sleep -Milliseconds 100; ")
            } else {
                let text = part.replace('\u{1}', "\\033").replace('\u{2}', "\\007");
                format!("printf '{text}'; sleep 0.1; ")
            });
        }
        // The answer differs from the typed line in every shell.
        line.push_str(&if cfg!(windows) {
            format!("\"mark-$(1000+{n})\"\r")
        } else {
            format!("echo mark-$((1000+{n}))\r")
        });
        t.write(line.as_bytes());
        let mark = format!("mark-{}", 1000 + n);
        self.h.wait_for(&mark, |_| {
            t.with_model(|m| m.has_line_anywhere(&mark)) && !t.has_signals()
        });
    }
}

/// `OSC 7501` with `body`, in the notation of [`Setup::print`].
fn report(body: &str) -> String {
    format!("\u{1}]7501;{body}\u{2}")
}

#[test]
fn status_reports_notify_once_per_transition_and_only_when_not_looking() {
    let mut s = setup("notify-status");
    let (first, t) = s.new_tab();
    let working = report("state=working");
    let blocked = report("state=blocked:kind=permission");
    let done = report("state=done");

    s.print(&t, &[&working, &blocked, &blocked]);
    assert_eq!(s.fake.bodies(), [PERMISSION]);
    let title = s.fake.shown.lock().expect("notices")[0].title.clone();
    assert_eq!(title, "Session 1 \u{b7} ws");

    s.print(&t, &[&working, &done]);
    assert_eq!(s.fake.bodies(), [PERMISSION, FINISHED]);

    // In front of the user: nothing.
    s.set_active(true);
    s.print(&t, &[&working, &blocked, &working, &done]);
    assert_eq!(s.fake.bodies(), [PERMISSION, FINISHED]);

    // Nor about another terminal while Kiln has the keyboard.
    let (second, t2) = s.new_tab();
    assert_ne!(first, second);
    s.print(&t, &[&working, &blocked]);
    assert_eq!(s.fake.bodies(), [PERMISSION, FINISHED]);

    // A detached window's keyboard is Kiln's too.
    s.set_window(DETACHED, true);
    s.set_active(false);
    s.print(&t2, &[&working, &blocked]);
    assert_eq!(s.fake.bodies(), [PERMISSION, FINISHED]);

    // Gone to another program: what was held back stays unsent, the next one comes.
    s.set_window(DETACHED, false);
    s.print(&t2, &[&working, &done]);
    assert_eq!(s.fake.bodies(), [PERMISSION, FINISHED, FINISHED]);

    // A click on it brings its terminal in front.
    let clicked = s.fake.clicked.lock().expect("sender").clone();
    clicked
        .expect("sender")
        .send(Some(first))
        .expect("area listens");
    let area = s.area.clone();
    s.h.wait_for("the clicked terminal", |h| {
        area.read_with(&h.cx, |a, _| a.active_terminal(MAIN_WINDOW)) == Some(first)
    });
}

#[test]
fn the_settings_switches_silence_notifications() {
    let mut s = setup("notify-settings");
    let (_, t) = s.new_tab();
    let save = |s: &mut Setup, on: bool, finished: bool| {
        let view = s.h.view.clone();
        s.h.update(|window, cx| view.update(cx, |v, cx| v.open_settings(window, cx)));
        let settings =
            s.h.view
                .read_with(&s.h.cx, |v, _| v.settings_view().cloned())
                .expect("settings view");
        s.h.cx.update(|cx| {
            settings.update(cx, |v, cx| {
                v.set_notifications(on, finished, cx);
                v.save(cx);
            });
        });
        s.h.settle();
    };
    let working = report("state=working");
    let blocked = report("state=blocked:kind=permission");
    let done = report("state=done");

    save(&mut s, true, false);
    s.print(&t, &[&working, &done]);
    assert_eq!(s.fake.bodies(), [] as [&str; 0], "finished is switched off");
    s.print(&t, &[&working, &blocked]);
    assert_eq!(s.fake.bodies(), [PERMISSION]);

    save(&mut s, false, true);
    s.print(&t, &[&working, &done, &working, &blocked]);
    assert_eq!(s.fake.bodies(), [PERMISSION]);
    let stored = Settings::load_from(&s.h.dirs).expect("settings");
    assert!(!stored.notifications && stored.notify_when_finished);
}

#[test]
fn a_permission_prompt_sounds_even_in_front_of_the_user() {
    let mut s = setup("notify-sound");
    let (_, t) = s.new_tab();
    s.set_active(true);
    let working = report("state=working");
    let blocked = report("state=blocked:kind=permission");
    let done = report("state=done");

    s.print(&t, &[&working, &blocked, &blocked]);
    assert_eq!(s.chimes.played(), [Sound::Permission]);
    assert_eq!(s.fake.bodies(), [] as [&str; 0]);
    // The finished chime is off by default.
    s.print(&t, &[&working, &done]);
    assert_eq!(s.chimes.played(), [Sound::Permission]);

    // Out of sight: the notification leaves the sound to Kiln.
    s.set_active(false);
    s.print(&t, &[&working, &blocked]);
    assert_eq!(s.chimes.played(), [Sound::Permission, Sound::Permission]);
    assert!(s.fake.shown.lock().expect("notices")[0].silent);
}

/// A window torn down reports no loss of the keyboard: it must not go on holding back.
#[test]
fn a_removed_window_no_longer_has_the_keyboard() {
    let mut s = setup("notify-removed-window");
    let (id, t) = s.new_tab();
    let area = s.area.clone();
    let window =
        s.h.cx
            .update(|cx| area.update(cx, |a, cx| a.detach(id, cx)))
            .expect("detached");
    s.h.wait_for("its window", |h| {
        area.read_with(&h.cx, |a, _| a.window_handle(window).is_some())
    });
    let before = area.read_with(&s.h.cx, |a, _| a.window_handle(window));

    // Moved on the desktop: closed and opened again.
    s.set_window(window, true);
    let source = DragSource {
        window,
        screen: Some(gpui::point(5000.0, 4000.0)),
    };
    s.h.cx
        .update(|cx| area.update(cx, |a, cx| a.drag_out(id, source, cx)));
    s.h.wait_for("the window at the new place", |h| {
        area.read_with(&h.cx, |a, _| {
            a.window_handle(window).is_some_and(|w| Some(w) != before)
        })
    });
    s.print(
        &t,
        &[
            &report("state=working"),
            &report("state=blocked:kind=permission"),
        ],
    );
    assert_eq!(s.fake.bodies(), [PERMISSION]);

    // Emptied by a re-dock.
    s.set_window(window, true);
    s.h.cx
        .update(|cx| area.update(cx, |a, cx| a.redock(id, cx)));
    s.h.settle();
    s.print(&t, &[&report("state=working"), &report("state=done")]);
    assert_eq!(s.fake.bodies(), [PERMISSION, FINISHED]);
}

#[test]
fn muted_kiln_makes_no_sound_and_shows_nothing() {
    let mut s = setup("notify-muted");
    let (_, t) = s.new_tab();
    let working = report("state=working");
    let blocked = report("state=blocked:kind=permission");
    let question = report("state=blocked:kind=input");
    let done = report("state=done");
    let view = s.h.view.clone();
    let toggle = |s: &mut Setup| {
        s.h.cx
            .update(|cx| view.update(cx, |v, cx| v.toggle_mute(cx)));
        s.h.settle();
    };
    let stored = |s: &Setup| Settings::load_from(&s.h.dirs).expect("settings");

    // Another writer of the file loses nothing to the bell.
    let mut other = stored(&s);
    other.sound_finished = true;
    other.save_to(&s.h.dirs).expect("saved");
    toggle(&mut s);
    assert!(stored(&s).muted && stored(&s).sound_finished);

    s.print(
        &t,
        &[&working, &blocked, &working, &question, &working, &done],
    );
    s.print(&t, &[working.as_str(), "\u{1}]9;hello\u{2}"]);
    assert_eq!(s.fake.bodies(), [] as [&str; 0]);
    assert_eq!(s.chimes.played(), [] as [Sound; 0]);

    // A save of the Settings page, whose copy is from before the bell, keeps it muted.
    toggle(&mut s);
    let open = s.h.view.clone();
    s.h.update(|window, cx| open.update(cx, |v, cx| v.open_settings(window, cx)));
    let page = open
        .read_with(&s.h.cx, |v, _| v.settings_view().cloned())
        .expect("settings view");
    toggle(&mut s);
    s.h.cx.update(|cx| page.update(cx, |v, cx| v.save(cx)));
    s.h.settle();
    assert!(stored(&s).muted);
    assert!(open.read_with(&s.h.cx, |v, _| v.muted()));

    toggle(&mut s);
    assert!(!stored(&s).muted);
    s.print(&t, &[&working, &blocked]);
    assert_eq!(s.fake.bodies(), [PERMISSION]);
    assert_eq!(s.chimes.played(), [Sound::Permission]);
}

#[test]
fn a_claude_left_idle_alerts_once_until_a_new_message() {
    let mut s = setup("notify-idle");
    let fake = fake_claude(&s.h);
    let (shell, _) = s.new_tab();
    let (id, t) = s.new_tab();
    let path = fake.display();
    t.write(
        if cfg!(windows) {
            format!("& '{path}'\r")
        } else {
            format!("'{path}'\r")
        }
        .as_bytes(),
    );
    let area = s.area.clone();
    wait_kind(&mut s.h, &area, id, Launch::Claude);
    // In front of the user: the chime, no notification.
    s.set_active(true);
    let check = |s: &mut Setup, minutes: i64| {
        let now = kiln_core::time::OffsetDateTime::now_utc()
            + kiln_core::time::Duration::minutes(minutes);
        let area = s.area.clone();
        s.h.cx.update(|cx| {
            area.update(cx, |a, cx| {
                a.check_idle(now, cx);
                (a.idle_alerting(id), a.idle_alerting(shell))
            })
        })
    };

    assert_eq!(check(&mut s, 0), (false, false));
    assert_eq!(check(&mut s, 49), (false, false));
    assert_eq!(check(&mut s, 51), (true, false), "never the shell");
    assert_eq!(check(&mut s, 120), (true, false));
    s.h.settle();
    assert_eq!(s.fake.bodies(), [] as [&str; 0]);
    assert_eq!(s.chimes.played(), [Sound::Idle]);
    s.set_active(false);

    // A message, typed now.
    t.write_user(b"x");
    assert_eq!(check(&mut s, 0), (false, false));
    assert_eq!(check(&mut s, 51), (true, false));
    assert_eq!(s.chimes.played(), [Sound::Idle, Sound::Idle]);
    // Gone to another program by now.
    assert_eq!(s.fake.bodies(), ["Idle for 50 minutes."]);

    // 0 in Settings turns the alert off.
    let view = s.h.view.clone();
    s.h.update(|window, cx| view.update(cx, |v, cx| v.open_settings(window, cx)));
    let settings =
        s.h.view
            .read_with(&s.h.cx, |v, _| v.settings_view().cloned())
            .expect("settings view");
    s.h.update(|window, cx| {
        settings.update(cx, |v, cx| {
            v.set_idle_minutes("0", window, cx);
            v.save(cx);
        });
    });
    s.h.settle();
    assert_eq!(check(&mut s, 500), (false, false));
}

#[test]
fn a_cleared_claude_is_not_called_idle() {
    hook_beside_this_test();
    let mut s = setup("notify-idle-clear");
    let fake = fake_claude(&s.h);
    let settings = Settings {
        agent_command: format!("\"{}\"", fake.display()),
        playwright_mcp_command: String::new(),
        ..Settings::load_from(&s.h.dirs).expect("settings")
    };
    let ws = kiln_core::Workspace::open(s.h.root.join("ws")).expect("Workspace");
    let area = s.area.clone();
    s.h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            a.set_context(ws, settings);
            a.start(MAIN_WINDOW, Launch::Claude, None, cx);
        });
    });
    s.h.wait_for("the Session", |h| {
        area.read_with(&h.cx, |a, _| {
            a.active_terminal(MAIN_WINDOW).is_some() && !a.sessions().is_empty()
        })
    });
    let (id, t) = active(&mut s.h, &area);
    wait_agent(&mut s.h, &t);
    wait_kind(&mut s.h, &area, id, Launch::Claude);
    let session = area.read_with(&s.h.cx, |a, _| a.sessions()[0].id.clone());
    let log = s.h.dirs.events_dir().join(format!("{session}.jsonl"));
    // Appends a hook event and waits until the app has read it.
    let hook = |s: &mut Setup, payload: &str| {
        let at = kiln_core::time::OffsetDateTime::now_utc();
        let ts = at
            .format(&kiln_core::time::format_description::well_known::Rfc3339)
            .expect("time");
        let line = format!(r#"{{"v":1,"ts":"{ts}","session":"{session}","payload":{payload}}}"#);
        append_line(&log, &format!("{line}\n")).expect("event log");
        s.h.wait_for("the hook event", |h| {
            area.read_with(&h.cx, |a, _| {
                a.attention()
                    .get(&session)
                    .is_some_and(|a| a.last_activity >= Some(at))
            })
        });
    };
    let alerting = |s: &mut Setup| {
        let later =
            kiln_core::time::OffsetDateTime::now_utc() + kiln_core::time::Duration::minutes(51);
        let area = s.area.clone();
        s.h.cx.update(|cx| {
            area.update(cx, |a, cx| {
                a.check_idle(later, cx);
                a.idle_alerting(id)
            })
        })
    };

    hook(
        &mut s,
        r#"{"hook_event_name":"UserPromptSubmit","prompt":"hi"}"#,
    );
    hook(&mut s, r#"{"hook_event_name":"Stop"}"#);
    hook(
        &mut s,
        r#"{"hook_event_name":"SessionEnd","reason":"clear"}"#,
    );
    hook(
        &mut s,
        r#"{"hook_event_name":"SessionStart","source":"clear"}"#,
    );
    assert!(!alerting(&mut s), "an empty conversation");
    s.h.settle();
    assert!(!s.fake.bodies().iter().any(|b| b.starts_with("Idle")));

    hook(
        &mut s,
        r#"{"hook_event_name":"UserPromptSubmit","prompt":"again"}"#,
    );
    hook(&mut s, r#"{"hook_event_name":"Stop"}"#);
    assert!(alerting(&mut s), "the new conversation has a message");
}

#[test]
fn a_shell_that_rings_is_not_claude() {
    let mut s = setup("notify-bell-shell");
    let (_, t) = s.new_tab();
    s.print(&t, &["\u{2}", "\u{1}]9;hello\u{2}"]);
    assert_eq!(s.fake.bodies(), [] as [&str; 0]);
}

/// A `claude` typed into a shell has no hooks; its bell still counts.
#[test]
fn a_typed_claude_that_rings_notifies_once() {
    let mut s = setup("notify-bell-claude");
    let fake = fake_claude(&s.h);
    let (id, t) = s.new_tab();
    let path = fake.display();
    t.write(
        if cfg!(windows) {
            format!("& '{path}'\r")
        } else {
            format!("'{path}'\r")
        }
        .as_bytes(),
    );
    let area = s.area.clone();
    wait_kind(&mut s.h, &area, id, Launch::Claude);
    // The stand-in rings for each line it is given (`cmd.exe` echoes the BEL).
    let ring: &[u8] = if cfg!(windows) {
        b"echo \x07\r"
    } else {
        b"ring\r"
    };
    t.write(ring);
    s.h.wait_for("the notice", |_| !s.fake.bodies().is_empty());
    let before = t.generation();
    t.write(ring);
    s.h.wait_for("the second ring", |_| {
        t.generation() > before && !t.has_signals()
    });
    assert_eq!(s.fake.bodies(), ["Claude wants your attention."]);
}

/// Kiln's own Session with a stand-in `claude`: its hook events, its bell and a Decision card.
#[test]
fn a_session_notifies_from_its_hook_events_and_decision_cards() {
    hook_beside_this_test();
    let mut s = setup("notify-session");
    let fake = fake_claude(&s.h);
    let settings = Settings {
        agent_command: format!("\"{}\"", fake.display()),
        playwright_mcp_command: String::new(),
        ..Settings::load_from(&s.h.dirs).expect("settings")
    };
    let ws = kiln_core::Workspace::open(s.h.root.join("ws")).expect("Workspace");
    let area = s.area.clone();
    let context = ws.clone();
    s.h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            a.set_context(context, settings);
            a.start(MAIN_WINDOW, Launch::Claude, None, cx);
        });
    });
    s.h.wait_for("the Session", |h| {
        area.read_with(&h.cx, |a, _| {
            a.active_terminal(MAIN_WINDOW).is_some() && !a.sessions().is_empty()
        })
    });
    let (id, t) = active(&mut s.h, &area);
    wait_agent(&mut s.h, &t);
    wait_kind(&mut s.h, &area, id, Launch::Claude);
    let session = area.read_with(&s.h.cx, |a, _| a.sessions()[0].clone());
    let log = s.h.dirs.events_dir().join(format!("{}.jsonl", session.id));
    let hook = |payload: &str| {
        let now = kiln_core::time::OffsetDateTime::now_utc()
            .format(&kiln_core::time::format_description::well_known::Rfc3339)
            .expect("time");
        let line = format!(
            r#"{{"v":1,"ts":"{now}","session":"{}","payload":{payload}}}"#,
            session.id
        );
        append_line(&log, &format!("{line}\n")).expect("event log");
    };

    hook(r#"{"hook_event_name":"UserPromptSubmit","prompt":"secret words"}"#);
    hook(
        r#"{"hook_event_name":"Notification","notification_type":"permission_prompt","message":"Claude needs your permission to use Bash"}"#,
    );
    s.h.wait_for("the permission notice", |_| !s.fake.bodies().is_empty());
    assert_eq!(s.fake.bodies(), [PERMISSION]);

    hook(r#"{"hook_event_name":"PostToolUse","tool_name":"Bash"}"#);
    hook(r#"{"hook_event_name":"Stop"}"#);
    s.h.wait_for("the finished notice", |_| s.fake.bodies().len() > 1);
    assert_eq!(s.fake.bodies(), [PERMISSION, FINISHED]);

    let mut card = Card::new(
        CardKind::Decision,
        "secret title",
        kiln_core::session::workspace_key_of(&ws),
    );
    card.session = Some(kiln_core::session::SessionId::parse(&session.id).expect("session ID"));
    CardStore::new(s.h.dirs.cards_file())
        .append_created(&card)
        .expect("card");
    s.h.wait_for("the decision notice", |_| s.fake.bodies().len() > 2);
    assert_eq!(s.fake.bodies()[2], "Claude has a decision for you.");
    let shown = s.fake.shown.lock().expect("notices").clone();
    assert!(shown.iter().all(|n| n.terminal == Some(id)
        && !n.title.contains("secret")
        && !n.body.contains("secret")));
}

/// Writes a statusline snapshot with the 5-hour limit at `used`, then waits until it is read.
fn five_hour_at(s: &mut Setup, used: u32, resets_at: i64) {
    let ts = OffsetDateTime::now_utc().format(&Rfc3339).expect("a time");
    let line = format!(
        r#"{{"v":1,"ts":"{ts}","session":"s1","payload":{{"session_id":"c1","rate_limits":{{"five_hour":{{"used_percentage":{used},"resets_at":{resets_at}}}}}}}}}"#
    );
    let dir = s.h.dirs.statusline_dir();
    std::fs::create_dir_all(&dir).expect("statusline dir");
    std::fs::write(dir.join("s1.json"), line).expect("a snapshot");
    let area = s.area.clone();
    s.h.wait_for("the reading", |h| {
        area.read_with(&h.cx, |a, _| {
            a.usage()
                .limits
                .five_hour
                .is_some_and(|l| l.used_percentage == used && l.resets_at == Some(resets_at))
        })
    });
}

#[test]
fn the_5_hour_limit_warns_once_per_window() {
    let mut s = setup("notify-limit");
    s.new_tab();
    s.set_active(false);
    let area = s.area.clone();
    let notice = |s: &Setup| area.read_with(&s.h.cx, |a, _| a.notice().map(str::to_owned));
    let reset = OffsetDateTime::now_utc().unix_timestamp() + 80 * 60;

    five_hour_at(&mut s, 81, reset);
    five_hour_at(&mut s, 85, reset);
    {
        let shown = s.fake.shown.lock().expect("notices");
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].terminal, None);
        assert_eq!(shown[0].title, "81% of the 5-hour limit used");
        assert!(shown[0].body.starts_with("Resets in 1 h "));
    }
    assert_eq!(notice(&s), None);
    assert_eq!(s.chimes.played(), [] as [Sound; 0]);
    let clicked = s.fake.clicked.lock().expect("sender").clone();
    clicked.expect("sender").send(None).expect("area listens");
    s.h.settle();

    s.set_active(true);
    five_hour_at(&mut s, 82, reset + 3600);
    assert!(notice(&s).is_some_and(|n| n.starts_with("82% of the 5-hour limit used. Resets in")));
    assert_eq!(s.fake.bodies().len(), 1);

    s.set_active(false);
    let view = s.h.view.clone();
    s.h.cx
        .update(|cx| view.update(cx, |v, cx| v.toggle_mute(cx)));
    s.h.settle();
    five_hour_at(&mut s, 90, reset + 7200);
    assert!(notice(&s).is_some_and(|n| n.starts_with("90% ")));
    assert_eq!(s.fake.bodies().len(), 1);
}

#[test]
fn keep_awake_is_checked_without_a_successful_poll() {
    struct Held(std::rc::Rc<std::cell::Cell<bool>>);
    impl Holder for Held {
        fn hold(&mut self) {
            self.0.set(true);
        }
        fn release(&mut self) {
            self.0.set(false);
        }
    }
    let mut s = setup("keep-awake");
    let held = std::rc::Rc::default();
    let holder = Held(std::rc::Rc::clone(&held));
    let area = s.area.clone();
    s.h.cx.update(|cx| {
        area.update(cx, |a, _| {
            a.awake = Awake::new(Box::new(holder));
            a.awake.update(true, true, std::time::Instant::now());
            // No poll can run now, and without settings nothing may be held.
            a.context = None;
        })
    });
    assert!(held.get());
    s.h.cx.advance_clock(std::time::Duration::from_secs(5));
    s.h.settle();
    assert!(!held.get());
}
