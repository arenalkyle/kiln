//! Warnings with two fake Claude Sessions on one file, their hook events written by hand.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use gpui::{AppContext as _, Entity, MouseMoveEvent, PlatformInput, px};
use kiln_core::events::append_line;
use kiln_core::inbox::{EntryKind, Inbox};
use kiln_core::patterns::{self, HiddenWarnings};
use kiln_core::settings::Settings;
use kiln_core::terminal::TerminalId;
use kiln_core::time::OffsetDateTime;
use kiln_core::windows::MAIN_WINDOW;

use super::sessions::{
    active, area, fake_claude, hook_beside_this_test, wait_agent, wait_greeting,
};
use super::settings::resize;
use super::{Harness, LOADED_TIMEOUT, ScreenKind};
use crate::hide_form::HideForm;
use crate::popups::Popups;
use crate::session_bar::Launch;
use crate::terminal_area::TerminalArea;
use crate::ui::painted_bounds;

fn git(repo: &Path, args: &[&str]) {
    let done = Command::new("git")
        .current_dir(repo)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .expect("git");
    assert!(done.status.success(), "git {args:?}: {done:?}");
}

/// Two Sessions of a fake Claude in one checkout, Session 2 in front, both having edited `a.rs`.
struct Pair {
    h: Harness,
    area: Entity<TerminalArea>,
    terminals: Vec<TerminalId>,
    sessions: Vec<String>,
    folder: String,
    repo: PathBuf,
}

impl Pair {
    fn new(name: &str) -> Self {
        hook_beside_this_test();
        let mut h = Harness::sized(name, 900.0);
        h.limit = LOADED_TIMEOUT;
        h.open_workspace();
        let fake = fake_claude(&h);
        let area = area(&mut h);
        let settings = Settings {
            agent_command: format!("\"{}\"", fake.display()),
            playwright_mcp_command: String::new(),
            tickets_enabled: false,
            ..Settings::load_from(&h.dirs).expect("settings")
        };
        let ws = h.root.join("ws");
        let repo = h.neutral().join("repo");
        std::fs::create_dir_all(&repo).expect("repo");
        git(&repo, &["init", "-q"]);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "start"]);
        std::fs::write(repo.join("a.rs"), "fn a() {}\n").expect("a file");
        h.cx.update(|cx| {
            area.update(cx, |a, _| {
                let ws = kiln_core::Workspace::open(&ws).expect("Workspace");
                a.set_context(ws, settings);
                a.set_cwd(repo.clone());
            });
        });
        let mut terminals = Vec::new();
        for n in 1..=2 {
            h.cx.update(|cx| {
                area.update(cx, |a, cx| a.start(MAIN_WINDOW, Launch::Claude, None, cx));
            });
            h.wait_for("the Session's tab", |h| {
                area.read_with(&h.cx, |a, _| {
                    a.active_terminal(MAIN_WINDOW)
                        .is_some_and(|t| !terminals.contains(&t))
                })
            });
            let (id, t) = active(&mut h, &area);
            wait_agent(&mut h, &t);
            wait_greeting(&mut h, &t);
            h.wait_for("the Session's chip", |h| {
                area.read_with(&h.cx, |a, _| a.chips().len() == n)
            });
            terminals.push(id);
        }
        let sessions: Vec<String> = area.read_with(&h.cx, |a, _| {
            terminals
                .iter()
                .map(|t| a.session_in(*t).expect("a Session").id.clone())
                .collect()
        });
        let folder = repo.display().to_string().replace('\\', "/");
        let pair = Self {
            h,
            area,
            terminals,
            sessions,
            folder,
            repo,
        };
        pair.edit("a.rs");
        pair
    }

    fn hook(&self, session: usize, mut payload: serde_json::Value) {
        let session = &self.sessions[session];
        let ts = OffsetDateTime::now_utc()
            .format(&kiln_core::time::format_description::well_known::Rfc3339)
            .expect("a time");
        payload["cwd"] = serde_json::json!(self.folder);
        let line = serde_json::json!({"v": 1, "ts": ts, "session": session, "payload": payload});
        let log = self.h.dirs.events_dir().join(format!("{session}.jsonl"));
        append_line(&log, &format!("{line}\n")).expect("event log");
    }

    /// Both Sessions edit `file`.
    fn edit(&self, file: &str) {
        for session in 0..2 {
            self.hook(
                session,
                serde_json::json!({"hook_event_name": "PostToolUse", "tool_name": "Edit",
                "tool_input": {"file_path": format!("{}/{file}", self.folder)}}),
            );
        }
    }

    fn run(&self, session: usize, command: &str) {
        for event in ["PreToolUse", "PostToolUse"] {
            self.hook(
                session,
                serde_json::json!({"hook_event_name": event, "tool_name": "Bash",
                "tool_use_id": command, "tool_input": {"command": command}}),
            );
        }
    }

    fn kept(&self, words: &str) -> bool {
        self.area.read_with(&self.h.cx, |a, _| {
            a.inbox().iter().any(|e| e.text.contains(words))
        })
    }

    fn popped(&self, words: &str) -> bool {
        let popups = self.area.read_with(&self.h.cx, |a, _| a.popups().clone());
        popups.read_with(&self.h.cx, |p, _| {
            p.shown().iter().any(|p| p.text.contains(words))
        })
    }

    fn wait_kept(&mut self, words: &str) {
        let area = self.area.clone();
        self.h.wait_for(words, |h| {
            area.read_with(&h.cx, |a, _| {
                a.inbox().iter().any(|e| e.text.contains(words))
            })
        });
    }

    fn hidden(&self) -> HiddenWarnings {
        Settings::load_from(&self.h.dirs)
            .expect("settings")
            .hidden_warnings
    }

    fn change_hidden(&mut self, f: impl FnOnce(&mut HiddenWarnings)) {
        let view = self.h.view.clone();
        self.h.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.change_settings(|s| f(&mut s.hidden_warnings), window, cx)
            })
        });
        self.h.settle();
    }
}

/// At `pair.wait_kept("Ran `git reset --hard`")`: Session 2 is in front: the other one's command
/// shows on its entry.
///
/// At `assert!(!pair.popped("Ran `git reset"));`: Warnings come up by themselves, without the log
/// being opened.
#[test]
fn two_sessions_on_one_file_name_each_other() {
    let mut pair = Pair::new("warnings");
    pair.run(0, "git reset --hard");
    let area = pair.area.clone();
    let popups = area.read_with(&pair.h.cx, |a, _| a.popups().clone());
    pair.h.wait_for("the other Session named", |h| {
        popups.read_with(&h.cx, |p, _| {
            p.shown()
                .iter()
                .any(|p| p.text.contains("Session 1 also changed a.rs"))
        })
    });
    pair.wait_kept("Ran `git reset --hard`");
    // Raised behind: counted, and no pop-up, also once its Session is in front.
    assert!(!pair.popped("Ran `git reset"));
    // The one in front shares the checkout: the same entry pops up in its words.
    assert!(pair.popped("Session 1 ran `git reset --hard` in a checkout this Session works in"));
    let entries = pair.area.read_with(&pair.h.cx, |a, _| {
        let reset = |e: &&kiln_core::inbox::Entry| e.text.contains("git reset");
        a.inbox().iter().filter(reset).count()
    });
    assert_eq!(entries, 1);
    let first = pair.terminals[0];
    pair.h.cx.update(|cx| {
        area.update(cx, |a, cx| a.show_numbered(MAIN_WINDOW, first, cx));
    });
    pair.h.settle();
    assert!(!pair.popped("Ran `git reset"));
    let Pair {
        mut h, sessions, ..
    } = pair;
    assert!(area.read_with(&h.cx, |a, _| {
        a.unseen_warnings(&sessions[0])
            .iter()
            .any(|w| w.command == "git reset --hard")
    }));
    let count = area.read_with(&h.cx, |a, _| a.inbox().len());
    assert!(area.read_with(&h.cx, |a, _| {
        a.ticker_items()
            .iter()
            .any(|i| i.text == format!("{count} unseen"))
    }));

    h.cx.update(|cx| {
        h.view.update(cx, |v, cx| v.toggle_diff_panel(cx));
    });
    let panel = h
        .view
        .read_with(&h.cx, |v, _| v.diff_panel().cloned())
        .expect("diff sidebar");
    h.wait_for("the sidebar's words", |h| {
        panel.read_with(&h.cx, |p, cx| {
            p.repos()
                .iter()
                .any(|r| p.also(r, "a.rs", cx).as_deref() == Some("also Session 2"))
        })
    });
    h.screenshot_pending("warnings");

    // A restart: what was unseen still is.
    let after = Inbox::load(h.dirs.inbox_file(), OffsetDateTime::now_utc());
    assert_eq!(after.entries().len(), count);

    h.cx.update(|cx| area.update(cx, |a, cx| a.mark_all_seen(cx)));
    h.settle();
    let popups = area.read_with(&h.cx, |a, _| a.popups().clone());
    assert!(popups.read_with(&h.cx, |p, _| p.is_empty()));
    assert!(area.read_with(&h.cx, |a, _| a.inbox().is_empty()));
    assert!(area.read_with(&h.cx, |a, _| a.unseen_warnings(&sessions[0]).is_empty()));
    h.finish();
}

/// A pattern hides the command, also in a shared checkout, and clears what was unseen; the
/// same-file warning is a row of its own. Removing either brings back new ones only.
#[test]
fn a_hidden_warning_stays_hidden_until_new_ones_after_its_removal() {
    let mut pair = Pair::new("hidden-warnings");
    let area = pair.area.clone();
    // A file named `main` makes `git checkout main` discard.
    std::fs::write(pair.repo.join("main"), "x\n").expect("a file");

    // The same-file warning's own menu.
    let popups = area.read_with(&pair.h.cx, |a, _| a.popups().clone());
    pair.h.wait_for("the same-file pop-up", |h| {
        popups.read_with(&h.cx, |p, _| !p.is_empty())
    });
    let key = popups.read_with(&pair.h.cx, |p, _| p.shown()[0].key.clone());
    pair.h.update(|window, cx| {
        popups.update(cx, |p, cx| p.open_menu(&key, window, cx));
    });
    let form = popups
        .read_with(&pair.h.cx, |p, _| p.menu())
        .expect("a menu");
    assert!(form.read_with(&pair.h.cx, |f, _| f.pattern().is_none()));
    pair.h.cx.update(|cx| form.update(cx, |f, cx| f.submit(cx)));
    pair.h.settle();
    assert!(pair.hidden().same_file);
    assert!(!pair.kept("also changed") && !pair.popped("also changed"));
    pair.edit("b.rs");
    pair.run(0, "git checkout main");
    pair.wait_kept("git checkout main");
    assert!(!pair.kept("also changed"));

    // The menu of the inbox row, which proposes the pattern.
    let before = area.read_with(&pair.h.cx, |a, _| a.inbox().len());
    let (id, words) = area.read_with(&pair.h.cx, |a, _| {
        let entry = a.inbox().iter().find(|e| e.text.contains("checkout main"));
        let entry = entry.expect("the entry");
        (entry.id.clone(), entry.words.clone())
    });
    let window = pair
        .h
        .view
        .read_with(&pair.h.cx, |v, _| v.main_window().cloned())
        .expect("the main window");
    let panel = window.read_with(&pair.h.cx, |w, _| w.cards_panel().clone());
    pair.h.update(|window, cx| {
        panel.update(cx, |p, cx| p.open_hide_menu(id, &words, window, cx));
    });
    let form = panel
        .read_with(&pair.h.cx, |p, _| p.hide_menu())
        .expect("a menu");
    pair.h.cx.update(|cx| form.update(cx, |f, cx| f.submit(cx)));
    pair.h.settle();
    assert_eq!(pair.hidden().patterns, ["git checkout *"]);
    assert!(!pair.kept("git checkout"));
    assert_eq!(
        area.read_with(&pair.h.cx, |a, _| a.inbox().len()),
        before - 1
    );

    // In front, in a shared checkout, and as part of a chain.
    pair.run(1, "git checkout .");
    pair.run(1, "git -C . checkout .");
    // Not a relative path: the checkout is in the temporary folder on Linux, where removing one
    // is no warning.
    pair.run(1, "git checkout . && rm -rf ~/y");
    pair.wait_kept("rm -rf ~/y");
    assert!(!pair.kept("git checkout") && !pair.popped("git checkout"));
    let session = pair.sessions[1].clone();
    area.read_with(&pair.h.cx, |a, _| {
        let unseen = a.unseen_warnings(&session);
        assert!(unseen.iter().all(|w| !w.command.contains("checkout")));
        // The activity log marks from all the Session's warnings, the hidden ones too.
        let warnings = &a.digests()[&session].warnings;
        assert!(warnings.iter().any(|w| w.command == "git checkout ."));
    });

    // The rows removed: nothing comes back, the next ones do.
    pair.change_hidden(|h| *h = HiddenWarnings::default());
    pair.edit("c.rs");
    pair.run(1, "git checkout -f");
    pair.wait_kept("git checkout -f");
    pair.wait_kept("also changed c.rs");
    assert!(!pair.kept("git checkout .") && !pair.kept("git checkout main"));
    assert!(!pair.kept("also changed a.rs") && !pair.kept("also changed b.rs"));
    assert!(pair.popped("git checkout -f") && pair.popped("also changed c.rs"));

    // A restart: the unseen are still counted, the hidden stay away, nothing pops up.
    let count = area.read_with(&pair.h.cx, |a, _| a.inbox().len());
    pair.h
        .cx
        .update(|cx| area.update(cx, |a, cx| a.restart_inbox(cx)));
    pair.h.settle();
    assert_eq!(area.read_with(&pair.h.cx, |a, _| a.inbox().len()), count);
    assert!(popups.read_with(&pair.h.cx, |p, _| p.is_empty()));
    pair.h.finish();
}

#[test]
fn settings_lists_hidden_warnings_to_add_and_remove() {
    let mut h = Harness::new("hidden-settings");
    h.open_workspace();
    let page = |h: &mut Harness| {
        let view = h.view.clone();
        h.update(|window, cx| view.update(cx, |v, cx| v.open_settings(window, cx)));
        h.view
            .read_with(&h.cx, |v, _| v.settings_view().cloned())
            .expect("settings view")
    };
    let stored = |h: &Harness| {
        Settings::load_from(&h.dirs)
            .expect("settings")
            .hidden_warnings
            .patterns
    };
    let settings = page(&mut h);
    h.update(|window, cx| {
        settings.update(cx, |s, cx| {
            s.add_pattern("git push *", window, cx);
            s.add_pattern("*", window, cx);
        });
    });
    h.cx.update(|cx| settings.update(cx, |s, cx| s.save(cx)));
    h.settle();
    let error = settings.read_with(&h.cx, |s, _| s.footer_error());
    assert!(error.is_some_and(|e| e.contains("name of a program")));
    assert!(stored(&h).is_empty());
    h.cx.update(|cx| {
        settings.update(cx, |s, cx| {
            s.remove_pattern(1, cx);
            s.save(cx);
        });
    });
    h.close_settings();
    h.wait_for("the main screen", |h| h.screen() == ScreenKind::Main);
    assert_eq!(stored(&h), ["git push *"]);

    let settings = page(&mut h);
    h.update(|window, cx| {
        settings.update(cx, |s, cx| {
            s.remove_pattern(0, cx);
            s.add_pattern("rm -rf out", window, cx);
            s.save(cx);
        });
    });
    h.close_settings();
    h.wait_for("the main screen", |h| h.screen() == ScreenKind::Main);
    assert_eq!(stored(&h), ["rm -rf out"]);

    // Hidden and removed elsewhere while the page is open: its Save keeps both.
    let view = h.view.clone();
    let settings = page(&mut h);
    h.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.change_settings(
                |s| s.hidden_warnings.patterns = vec!["git push *".into()],
                window,
                cx,
            )
        });
        settings.update(cx, |s, cx| {
            s.add_pattern("git clean *", window, cx);
            s.save(cx);
        });
    });
    h.close_settings();
    h.wait_for("the main screen", |h| h.screen() == ScreenKind::Main);
    assert_eq!(stored(&h), ["git push *", "git clean *"]);
    h.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.change_settings(
                |s| s.hidden_warnings.patterns = vec!["rm -rf out".into()],
                window,
                cx,
            )
        })
    });

    // The same-file warning is a row too.
    h.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.change_settings(|s| s.hidden_warnings.same_file = true, window, cx)
        })
    });
    let settings = page(&mut h);
    h.cx.update(|cx| {
        settings.update(cx, |s, cx| {
            s.show_same_file(cx);
            s.save(cx);
        });
    });
    h.close_settings();
    h.wait_for("the main screen", |h| h.screen() == ScreenKind::Main);
    let after = Settings::load_from(&h.dirs).expect("settings");
    assert!(!after.hidden_warnings.same_file);
    assert_eq!(stored(&h), ["rm -rf out"]);
    h.finish();
}

#[test]
fn a_failed_save_is_kept_once_and_a_result_is_not() {
    let mut h = Harness::sized("messages", 900.0);
    h.open_workspace();
    let area = area(&mut h);
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            a.set_error("Could not save settings: no".into(), cx);
            a.set_error("Could not save settings: no".into(), cx);
            a.set_notice("Answered.".into(), cx);
        });
    });
    let popups = area.read_with(&h.cx, |a, _| a.popups().clone());
    assert_eq!(popups.read_with(&h.cx, |p, _| p.shown().len()), 2);
    // "Seen" takes the pop-up and the inbox entry together.
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            a.set_error("Could not open it: no".into(), cx);
            let id = a.inbox().last().expect("an entry").id.clone();
            a.mark_seen(&id, cx);
        });
    });
    assert_eq!(popups.read_with(&h.cx, |p, _| p.shown().len()), 2);
    assert_eq!(area.read_with(&h.cx, |a, _| a.inbox().len()), 1);
    h.wait_for("the pop-ups to leave", |h| {
        popups.read_with(&h.cx, |p, _| p.is_empty())
    });
    assert_eq!(area.read_with(&h.cx, |a, _| a.inbox().len()), 1);
    let after = Inbox::load(h.dirs.inbox_file(), OffsetDateTime::now_utc());
    assert_eq!(after.entries().len(), 1);
    h.finish();
}

/// Passes `millis` of the app's time.
fn pass(h: &mut Harness, millis: u64) {
    for _ in 0..millis / 100 {
        h.cx.advance_clock(Duration::from_millis(100));
        h.settle();
    }
}

#[test]
fn the_log_under_pop_ups_keeps_its_height_and_stays_open() {
    let mut pair = Pair::new("popups-log");
    pair.wait_kept("also changed a.rs");
    let area = pair.area.clone();
    let popups = area.read_with(&pair.h.cx, |a, _| a.popups().clone());
    let window = pair
        .h
        .view
        .read_with(&pair.h.cx, |v, _| v.main_window().cloned())
        .expect("main window");
    let feed = window.read_with(&pair.h.cx, |w, _| w.feed().clone());
    let terminal = pair.terminals[1];
    area.read_with(&pair.h.cx, |a, _| a.terminal(terminal))
        .expect("the terminal")
        .set_claude_seen(true);
    pair.h.wait_for("the log's steps", |h| {
        feed.read_with(&h.cx, |f, cx| f.has_steps(cx))
    });
    let note = |h: &mut Harness| {
        h.cx.update(|cx| area.update(cx, |a, cx| a.set_notice("Answered.".into(), cx)));
        h.settle();
    };
    let card = || painted_bounds("activity-feed").expect("the log");

    // Opened under a pop-up: the stack stands above it, and it is held as first painted.
    note(&mut pair.h);
    pair.h
        .update(|window, cx| feed.update(cx, |f, cx| f.toggle(window, cx)));
    pair.h.settle();
    pass(&mut pair.h, 500);
    let held = card().size.height;
    let stack = painted_bounds("popups").expect("the stack");
    assert!(held > px(0.0));
    assert!(stack.bottom() <= card().top(), "{stack:?} {:?}", card());
    for file in ["b.rs", "c.rs", "d.rs"] {
        pair.edit(file);
    }
    for _ in 0..4 {
        note(&mut pair.h);
        pass(&mut pair.h, 3000);
        assert_eq!(card().size.height, held);
    }
    assert!(feed.read_with(&pair.h.cx, |f, _| f.is_open()), "past 8 s");

    // The pop-ups gone: the new steps show, and it closes 8 s later.
    clear_popups(&mut pair.h, &popups);
    pass(&mut pair.h, 500);
    assert!(card().size.height > held);
    pass(&mut pair.h, 9000);
    assert!(!feed.read_with(&pair.h.cx, |f, _| f.is_open()));
    pair.h.finish();
}

fn clear_popups(h: &mut Harness, popups: &Entity<Popups>) {
    h.cx.update(|cx| popups.update(cx, Popups::clear));
    h.settle();
}

#[test]
fn pop_ups_wait_out_settings_and_a_window_switch() {
    let mut h = Harness::sized("popups-held", 900.0);
    h.open_workspace();
    let dir = h.neutral().to_path_buf();
    h.fake_shell(&dir, &["a shell"]);
    let area = area(&mut h);
    let popups = area.read_with(&h.cx, |a, _| a.popups().clone());
    let shown = |h: &Harness| popups.read_with(&h.cx, |p, _| p.shown().len());
    let note = |h: &mut Harness| {
        h.cx.update(|cx| area.update(cx, |a, cx| a.set_notice("Answered.".into(), cx)));
        h.settle();
    };

    // Raised while Settings cover the main window, or just before: still there after.
    resize(&mut h, 600.0, 700.0);
    note(&mut h);
    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.open_settings(window, cx)));
    h.settle();
    note(&mut h);
    pass(&mut h, 10_000);
    assert_eq!(shown(&h), 2);
    let settings = h
        .view
        .read_with(&h.cx, |v, _| v.settings_view().cloned())
        .expect("settings view");
    h.cx.update(|cx| settings.update(cx, |s, cx| s.save(cx)));
    h.close_settings();
    h.wait_for("the main screen", |h| h.screen() == ScreenKind::Main);
    h.settle();
    pass(&mut h, 6000);
    assert_eq!(shown(&h), 0);

    // The pointer over one holds it; a window switch, which no pointer event follows, lets go.
    note(&mut h);
    // The pointer finds only what the last frame drew.
    h.update(|window, cx| window.draw(cx).clear(cx));
    let over = painted_bounds("popups").expect("the stack").center();
    h.update(|window, cx| {
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: over,
                ..MouseMoveEvent::default()
            }),
            cx,
        );
    });
    h.settle();
    pass(&mut h, 10_000);
    assert_eq!(shown(&h), 1);
    h.cx.update(|cx| area.update(cx, |a, cx| a.window_switched(cx)));
    pass(&mut h, 6000);
    assert_eq!(shown(&h), 0);
    h.finish();
}

#[test]
fn a_limit_is_kept_and_pops_up_only_when_asked() {
    let mut h = Harness::sized("limit", 900.0);
    h.open_workspace();
    let area = area(&mut h);
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            a.set_limit("5-hour limit reached".into(), true, cx);
            a.set_limit("Weekly limit reached".into(), false, cx);
        });
    });
    h.settle();
    let popups = area.read_with(&h.cx, |a, _| a.popups().clone());
    let texts: Vec<String> = popups.read_with(&h.cx, |p, _| {
        p.shown().iter().map(|p| p.text.clone()).collect()
    });
    assert_eq!(texts, ["5-hour limit reached"]);
    let kept = Inbox::load(h.dirs.inbox_file(), OffsetDateTime::now_utc());
    let kinds: Vec<_> = kept.entries().iter().map(|e| e.kind).collect();
    assert_eq!(kinds, [EntryKind::Limit, EntryKind::Limit]);
    h.finish();
}

/// The field drops line breaks and tabs: what it holds must still match the command.
#[test]
fn a_proposal_with_line_breaks_and_tabs_survives_the_field() {
    let mut pair = Pair::new("multi-line-pattern");
    for gap in ["\n", "\r\n", "\t"] {
        // A command fed by a pipe, kept whole.
        let whole = ["", &format!("ls a |{gap}xargs rm -rf")].map(str::to_owned);
        let value = pair.h.update(|window, cx| {
            let form = cx.new(|cx| HideForm::new(&whole, window, cx));
            let input = form.read(cx).pattern().expect("a field");
            input.read(cx).value()
        });
        assert!(patterns::matches(&value, &whole), "{gap:?}: {value}");
        let words = ["psql", "-c", &format!("{gap}DROP TABLE users;{gap}")].map(str::to_owned);
        let value = pair.h.update(|window, cx| {
            let form = cx.new(|cx| HideForm::new(&words, window, cx));
            let input = form.read(cx).pattern().expect("a field");
            input.read(cx).value()
        });
        assert!(patterns::matches(&value, &words), "{gap:?}: {value}");
        let one_line = ["psql", "-c", "DROP TABLE users;"].map(str::to_owned);
        assert!(!patterns::matches(&value, &one_line), "{gap:?}: {value}");
    }
}

/// A line break in a pattern of `settings.toml` is shown as its symbol, and Save keeps it.
#[test]
fn saving_settings_keeps_the_meaning_of_a_pattern_with_a_line_break() {
    let mut pair = Pair::new("settings-line-break");
    let words = ["psql", "-c", "\nDROP TABLE users;"].map(str::to_owned);
    let saved = "psql -c \"\nDROP TABLE users;\"".to_owned();
    pair.change_hidden(|h| h.patterns = vec![saved.clone()]);
    let view = pair.h.view.clone();
    pair.h
        .update(|window, cx| view.update(cx, |v, cx| v.open_settings(window, cx)));
    let settings = pair
        .h
        .view
        .read_with(&pair.h.cx, |v, _| v.settings_view().cloned())
        .expect("settings view");
    pair.h
        .cx
        .update(|cx| settings.update(cx, |v, cx| v.save(cx)));
    pair.h.settle();
    let stored = pair.hidden().patterns;
    assert!(
        stored.iter().any(|p| patterns::matches(p, &words)),
        "{stored:?}"
    );
}
