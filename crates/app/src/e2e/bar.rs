//! The Session bar as the only tab list: every tab is there, and a click, the `x`, a middle click
//! and a drag do what a tab strip did.

use std::cell::RefCell;
use std::collections::HashMap;

use gpui::{
    Bounds, Entity, Focusable, KeyDownEvent, KeyUpEvent, Keystroke, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, point, px,
};
use kiln_core::Settings;
use kiln_core::layout::Axis;
use kiln_core::terminal::TerminalId;
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;
use super::sessions::{
    active, area, click, fake_claude, hook_beside_this_test, screen_rows, send, wait_agent,
};
use crate::session_bar::{Badge, Launch, SessionBar, rows};
use crate::terminal_area::TerminalArea;

/// Where the bar last drew the entry of `id`.
fn row(id: TerminalId) -> Bounds<Pixels> {
    rows::BOUNDS
        .with_borrow(|r| r.get(&id).copied())
        .expect("an entry in the bar")
}

fn bar(h: &mut Harness) -> Entity<SessionBar> {
    h.view
        .read_with(&h.cx, |v, _| v.session_bar().cloned())
        .expect("Session bar")
}

/// A key pressed and let go: a focused element clicks on the release.
fn tap(h: &mut Harness, key: &'static str) {
    let keystroke = Keystroke::parse(key).expect("keystroke");
    h.update(|window, cx| {
        window.dispatch_event(
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            }),
            cx,
        );
        window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
    });
    h.settle();
}

fn focus_entry(h: &mut Harness, bar: &Entity<SessionBar>, id: TerminalId) {
    let focus = bar
        .read_with(&h.cx, |b, _| b.entry_focus(id))
        .expect("an entry's focus");
    h.update(|window, cx| window.focus(&focus, cx));
    h.settle();
}

fn entry_has_focus(h: &mut Harness, bar: &Entity<SessionBar>, id: TerminalId) -> bool {
    let bar = bar.clone();
    h.update(|window, cx| {
        bar.read(cx)
            .entry_focus(id)
            .is_some_and(|f| f.is_focused(window))
    })
}

fn menu(h: &mut Harness, bar: &Entity<SessionBar>) -> Option<(TerminalId, Option<usize>)> {
    let bar = bar.clone();
    h.update(|window, cx| bar.read(cx).entry_menu(window))
}

fn move_to(h: &mut Harness, position: Point<Pixels>, pressed: Option<MouseButton>) {
    send(
        h,
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: pressed,
            ..MouseMoveEvent::default()
        }),
    );
}

fn tabs(h: &mut Harness, area: &Entity<TerminalArea>) -> Vec<TerminalId> {
    area.read_with(&h.cx, |a, _| a.windows().terminal_ids())
}

/// At `let cwd = h.neutral().to_path_buf();`: The header shows the shell's folder and branch: under
/// the checkout both differ per run.
///
/// At `h.wait_for("the prompt", |_|`: A prompt still on its way would change the terminal between
/// the screenshot's two captures.
///
/// At `let position = row(shell).center();`: A middle click closes too.
#[test]
fn every_tab_is_in_the_bar_and_it_switches_closes_and_splits() {
    let mut h = Harness::new("session-bar");
    h.open_workspace();
    let area = area(&mut h);
    let cwd = h.neutral().to_path_buf();
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            a.set_cwd(cwd);
            a.new_tab(MAIN_WINDOW, cx);
        })
    });
    h.settle();
    let (shell, t) = active(&mut h, &area);
    h.wait_for("the prompt", |_| {
        t.with_model(|m| {
            (0..m.size().lines).any(|l| m.line_text(l as i32).ends_with(['>', '$', '#', '%']))
        })
    });
    let path = h.root.join("ws/notes.txt");
    std::fs::write(&path, "one\n").expect("a file");
    h.cx.update(|cx| area.update(cx, |a, cx| a.open_file(&path, cx)))
        .expect("File tab");
    h.settle();
    let file = area
        .read_with(&h.cx, |a, _| a.active_terminal(MAIN_WINDOW))
        .expect("the File tab");
    h.screenshot_pending("session-bar");
    assert!(
        row(shell).top() < row(file).top(),
        "terminals come before other tabs"
    );

    click(&mut h, row(shell).center());
    assert_eq!(
        area.read_with(&h.cx, |a, _| a.active_terminal(MAIN_WINDOW)),
        Some(shell)
    );

    let pane = area.read_with(&h.cx, |a, _| {
        let pane = a.layout().focus();
        a.pane_bounds().borrow()[&(MAIN_WINDOW, pane)]
    });
    let to = point(pane.right() - px(20.0), pane.center().y);
    let from = row(file).center();
    send(
        &mut h,
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: from,
            click_count: 1,
            ..MouseDownEvent::default()
        }),
    );
    let held = Some(MouseButton::Left);
    move_to(&mut h, point(from.x + px(20.0), from.y), held);
    move_to(&mut h, to, held);
    send(
        &mut h,
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: to,
            click_count: 1,
            ..MouseUpEvent::default()
        }),
    );
    assert_eq!(area.read_with(&h.cx, |a, _| a.summary().panes), 2);

    assert_eq!(
        row(shell).size.width,
        px(58.0),
        "68 px less 4 px on each side and the entry's own border"
    );

    let bar = bar(&mut h);
    focus_entry(&mut h, &bar, file);
    h.press("shift-f10");
    assert_eq!(menu(&mut h, &bar), Some((file, Some(0))));
    h.press("escape");
    assert_eq!(menu(&mut h, &bar), None);
    assert!(entry_has_focus(&mut h, &bar, file), "Esc gives focus back");
    h.press("menu");
    tap(&mut h, "enter");
    assert_eq!(tabs(&mut h, &area), [shell]);
    assert_eq!(area.read_with(&h.cx, |a, _| a.summary().panes), 1);

    let position = row(shell).center();
    send(
        &mut h,
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Middle,
            position,
            click_count: 1,
            ..MouseDownEvent::default()
        }),
    );
    assert_eq!(tabs(&mut h, &area), []);
    h.finish();
}

/// A File tab with unsaved edits says so in the bar.
#[test]
fn an_unsaved_file_tab_has_a_dot_and_says_so() {
    let mut h = Harness::new("bar-unsaved");
    h.open_workspace();
    let area = area(&mut h);
    let path = h.root.join("ws/notes.txt");
    std::fs::write(&path, "one\n").expect("a file");
    h.cx.update(|cx| area.update(cx, |a, cx| a.open_file(&path, cx)))
        .expect("File tab");
    h.settle();
    let (file, view) = area.read_with(&h.cx, |a, _| {
        let id = a.active_terminal(MAIN_WINDOW).expect("the File tab");
        (id, a.file_view(id).expect("a File view").clone())
    });
    let bar = bar(&mut h);
    let words = |h: &mut Harness| {
        bar.update(&mut h.cx, |b, cx| b.entry_words(file, cx))
            .expect("an entry")
    };
    let (_, _, dot) = words(&mut h);
    assert!(!dot);
    h.update(|window, cx| view.update(cx, |v, cx| v.set_text("mine\n", window, cx)));
    h.settle();
    let (tip, name, dot) = words(&mut h);
    assert!(dot);
    assert_eq!(tip, "notes.txt \u{b7} unsaved changes");
    assert_eq!(name, "notes.txt, unsaved changes");
    h.finish();
}

fn places(h: &mut Harness, bar: &Entity<SessionBar>, id: TerminalId) -> [(Pixels, Pixels); 3] {
    rows::PLACES.with_borrow_mut(HashMap::clear);
    bar.update(&mut h.cx, |_, cx| cx.notify());
    h.settle();
    let left = row(id).left() - px(1.0);
    [0, 1, 2].map(|at| {
        let place = rows::PLACES
            .with_borrow(|p| p.get(&(id, at)).copied())
            .unwrap_or_default();
        (place.left() - left, place.size.width)
    })
}

const PLACES: [(Pixels, Pixels); 3] = [
    (px(3.0), px(18.0)),
    (px(23.0), px(18.0)),
    (px(43.0), px(14.0)),
];

#[test]
fn a_mark_has_its_own_place_for_1_10_and_99() {
    let mut h = Harness::new("bar-mark-places");
    h.open_workspace();
    let area = area(&mut h);
    let cwd = h.neutral().to_path_buf();
    h.cx.update(|cx| area.update(cx, |a, _| a.set_cwd(cwd)));
    let ids = [(); 3].map(|_| shell_tab(&mut h, &area));
    let numbered = [(ids[0], 1), (ids[1], 10), (ids[2], 99)];
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            a.renumber(&numbered);
            cx.notify();
        })
    });
    h.settle();
    let bar = bar(&mut h);
    let marks = [
        None,
        Some(Badge::Waiting),
        Some(Badge::Warning),
        Some(Badge::Idle),
        Some(Badge::Unsaved),
    ];
    for mark in marks {
        bar.update(&mut h.cx, |b, _| {
            b.forced_marks = mark
                .into_iter()
                .flat_map(|m| ids.map(|id| (id, m)))
                .collect();
        });
        for (id, number) in numbered {
            assert_eq!(
                area.read_with(&h.cx, |a, _| a.numbers().get(id)),
                Some(number)
            );
            let got = places(&mut h, &bar, id);
            assert_eq!(row(id).size.width + px(2.0), px(60.0), "{number} {mark:?}");
            assert_eq!(got, PLACES, "{number} {mark:?}");
        }
    }
    h.finish();
}

#[test]
fn a_tab_without_a_number_keeps_the_places() {
    let mut h = Harness::new("bar-file-places");
    h.open_workspace();
    let area = area(&mut h);
    let path = h.root.join("ws/notes.txt");
    std::fs::write(&path, "one\n").expect("a file");
    h.cx.update(|cx| area.update(cx, |a, cx| a.open_file(&path, cx)))
        .expect("File tab");
    h.settle();
    let file = area
        .read_with(&h.cx, |a, _| a.active_terminal(MAIN_WINDOW))
        .expect("the File tab");
    assert_eq!(area.read_with(&h.cx, |a, _| a.numbers().get(file)), None);
    let bar = bar(&mut h);
    assert_eq!(places(&mut h, &bar, file), PLACES);
    h.finish();
}

/// Tab out of a menu closes it, and Esc in the start box gives the keyboard back.
#[test]
fn a_popover_closes_when_the_focus_leaves_it_and_esc_returns_it() {
    let mut h = Harness::new("bar-popover-focus");
    h.open_workspace();
    let area = area(&mut h);
    let path = h.root.join("ws/notes.txt");
    std::fs::write(&path, "one\n").expect("a file");
    h.cx.update(|cx| area.update(cx, |a, cx| a.open_file(&path, cx)))
        .expect("File tab");
    h.settle();
    let file = area
        .read_with(&h.cx, |a, _| a.active_terminal(MAIN_WINDOW))
        .expect("the File tab");
    let bar = bar(&mut h);
    // Focus listeners only hear of the focus in the front window.
    h.update(|window, _| window.activate_window());
    h.settle();

    focus_entry(&mut h, &bar, file);
    h.press("shift-f10");
    assert_eq!(menu(&mut h, &bar), Some((file, Some(0))));
    h.press("tab");
    assert_eq!(menu(&mut h, &bar), None, "Tab left the menu");

    focus_entry(&mut h, &bar, file);
    h.update(|window, cx| {
        bar.update(cx, |b, cx| {
            b.open_box(Launch::Shell, window, cx);
        })
    });
    h.settle();
    assert!(bar.read_with(&h.cx, |b, _| b.popover_open()));
    h.press("escape");
    assert!(!bar.read_with(&h.cx, |b, _| b.popover_open()));
    assert!(entry_has_focus(&mut h, &bar, file), "Esc gives focus back");
    h.finish();
}

/// A Session that changes folder moves to that folder's group and keeps the keyboard.
#[test]
fn a_session_moves_to_its_new_folders_group_and_keeps_the_focus() {
    let mut h = Harness::new("bar-groups");
    h.open_workspace();
    let area = area(&mut h);
    let cwd = h.neutral().to_path_buf();
    let dir = std::path::absolute(h.root.join("other-folder")).expect("absolute");
    std::fs::create_dir_all(&dir).expect("folder");
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            a.set_cwd(cwd);
            a.new_tab(MAIN_WINDOW, cx);
        })
    });
    h.settle();
    let (first, _) = active(&mut h, &area);
    h.cx.update(|cx| area.update(cx, |a, cx| a.split(MAIN_WINDOW, Axis::Row, cx)));
    h.wait_for("the second terminal", |h| {
        area.read_with(&h.cx, |a, _| a.active_terminal(MAIN_WINDOW) != Some(first))
    });
    let (second, t) = active(&mut h, &area);
    // Until both are polled, a symlinked start folder (macOS) can put them in two groups.
    h.wait_for("one folder for both terminals", |h| {
        area.read_with(&h.cx, |a, _| {
            let folder = |id| a.header(id).and_then(|x| x.folder.as_ref());
            folder(first).is_some() && folder(first) == folder(second)
        })
    });
    h.settle();
    let gap = |a, b| row(b).top() - row(a).bottom();
    let together = gap(first, second);

    let bar = bar(&mut h);
    focus_entry(&mut h, &bar, second);
    h.wait_for("the shell's prompt", |_| {
        screen_rows(&t).iter().any(|r| !r.trim().is_empty())
    });
    t.write(format!("cd \"{}\"\r", dir.display()).as_bytes());
    let folder = RefCell::new(None);
    h.wait_for_or(
        "a second group",
        |h| {
            h.settle();
            *folder.borrow_mut() = area.read_with(&h.cx, |a, _| {
                a.header(second).and_then(|x| x.folder.clone())
            });
            gap(first, second) > together
        },
        || {
            format!(
                "\nheader folder: {:?}\nscreen: {:#?}",
                folder.borrow(),
                screen_rows(&t)
            )
        },
    );
    assert!(entry_has_focus(&mut h, &bar, second));
    h.finish();
}

/// Opens a shell in the main window and returns its terminal.
fn shell_tab(h: &mut Harness, area: &Entity<TerminalArea>) -> TerminalId {
    h.cx.update(|cx| area.update(cx, |a, cx| a.new_tab(MAIN_WINDOW, cx)));
    h.settle();
    active(h, area).0
}

fn front(h: &mut Harness, area: &Entity<TerminalArea>) -> Option<TerminalId> {
    area.read_with(&h.cx, |a, _| a.active_terminal(a.windows().focused()))
}

/// Ctrl (macOS Cmd) with the digit `n`, of those the test presses.
fn number_key(n: u32) -> &'static str {
    let keys = match n {
        1 => ("ctrl-1", "cmd-1"),
        2 => ("ctrl-2", "cmd-2"),
        3 => ("ctrl-3", "cmd-3"),
        _ => ("ctrl-9", "cmd-9"),
    };
    if cfg!(target_os = "macos") {
        keys.1
    } else {
        keys.0
    }
}

#[test]
fn ctrl_number_goes_to_the_session_and_a_closed_one_frees_its_number() {
    let mut h = Harness::new("bar-numbers");
    h.open_workspace();
    let area = area(&mut h);
    let cwd = h.neutral().to_path_buf();
    h.cx.update(|cx| area.update(cx, |a, _| a.set_cwd(cwd)));
    let first = shell_tab(&mut h, &area);
    let second = shell_tab(&mut h, &area);
    let third = shell_tab(&mut h, &area);
    h.cx.update(|cx| area.update(cx, |a, cx| a.close_tab_now(second, cx)));
    h.settle();
    let again = shell_tab(&mut h, &area);
    let number = |h: &Harness, t| area.read_with(&h.cx, |a, _| a.numbers().get(t));
    assert_eq!(number(&h, again), Some(2));
    assert_eq!(number(&h, third), Some(3));

    h.press(number_key(1));
    assert_eq!(front(&mut h, &area), Some(first));
    h.press(number_key(2));
    assert_eq!(front(&mut h, &area), Some(again));
    h.press(number_key(9));
    assert_eq!(front(&mut h, &area), Some(again));

    let bar = bar(&mut h);
    let shortcut = if cfg!(target_os = "macos") {
        "cmd-shift-j"
    } else {
        "ctrl-shift-j"
    };
    h.press(shortcut);
    assert!(entry_has_focus(&mut h, &bar, again));
    tap(&mut h, "escape");
    assert!(!entry_has_focus(&mut h, &bar, again));
    h.press(shortcut);
    assert!(entry_has_focus(&mut h, &bar, again));
    h.press(number_key(3));
    assert_eq!(front(&mut h, &area), Some(third));

    h.cx.update(|cx| area.update(cx, |a, cx| a.detach_active(MAIN_WINDOW, cx)));
    h.settle();
    let main = h.window;
    let detached =
        h.cx.update(|cx| cx.windows().into_iter().find(|w| *w != main));
    let detached = detached.expect("the detached window");
    // Pressed in the detached window, the key reaches a terminal of the main one, and back.
    h.window = detached;
    h.settle();
    h.press(number_key(1));
    assert_eq!(front(&mut h, &area), Some(first));
    h.window = main;
    h.settle();
    h.press(number_key(3));
    assert_eq!(front(&mut h, &area), Some(third));
    area.read_with(&h.cx, |a, _| {
        assert_ne!(a.windows().window_of(third), Some(MAIN_WINDOW));
    });
    h.finish();
}

/// Whether the current window's keyboard is in the view of terminal `id`.
fn view_has_focus(h: &mut Harness, area: &Entity<TerminalArea>, id: TerminalId) -> bool {
    let area = area.clone();
    h.update(|window, cx| {
        area.read(cx)
            .view(id)
            .is_some_and(|v| v.focus_handle(cx).is_focused(window))
    })
}

#[test]
fn a_tab_that_leaves_its_window_does_not_take_the_keys_with_it() {
    let mut h = Harness::new("bar-moved-focus");
    h.open_workspace();
    let area = area(&mut h);
    let cwd = h.neutral().to_path_buf();
    h.cx.update(|cx| area.update(cx, |a, _| a.set_cwd(cwd)));
    let first = shell_tab(&mut h, &area);
    let second = shell_tab(&mut h, &area);
    let third = shell_tab(&mut h, &area);
    assert!(view_has_focus(&mut h, &area, third));

    let to =
        h.cx.update(|cx| area.update(cx, |a, cx| a.detach(third, cx)));
    let to = to.expect("a second window");
    h.settle();
    assert!(view_has_focus(&mut h, &area, second));

    h.cx.update(|cx| area.update(cx, |a, cx| a.move_to_window(second, to, cx)));
    h.settle();
    assert!(view_has_focus(&mut h, &area, first));
    h.press(number_key(3));
    assert_eq!(front(&mut h, &area), Some(third));
    h.finish();
}

#[test]
fn the_session_bar_shortcut_works_from_a_detached_window() {
    let mut h = Harness::new("bar-detached-shortcut");
    h.open_workspace();
    let area = area(&mut h);
    let cwd = h.neutral().to_path_buf();
    h.cx.update(|cx| area.update(cx, |a, _| a.set_cwd(cwd)));
    shell_tab(&mut h, &area);
    let second = shell_tab(&mut h, &area);
    let main = h.window;
    h.cx.update(|cx| area.update(cx, |a, cx| a.detach(second, cx)));
    h.settle();
    let detached =
        h.cx.update(|cx| cx.windows().into_iter().find(|w| *w != main));
    h.window = detached.expect("the detached window");
    h.settle();
    assert!(view_has_focus(&mut h, &area, second));

    h.press(if cfg!(target_os = "macos") {
        "cmd-shift-j"
    } else {
        "ctrl-shift-j"
    });
    // The window's own bar took the keyboard: only an entry's Esc gives it back.
    assert!(!view_has_focus(&mut h, &area, second));
    tap(&mut h, "escape");
    assert!(view_has_focus(&mut h, &area, second));
    h.finish();
}

#[test]
fn leaving_the_bar_forgets_where_escape_went_back_to() {
    let mut h = Harness::new("bar-came-from");
    h.open_workspace();
    let area = area(&mut h);
    let cwd = h.neutral().to_path_buf();
    h.cx.update(|cx| area.update(cx, |a, _| a.set_cwd(cwd)));
    let first = shell_tab(&mut h, &area);
    let second = shell_tab(&mut h, &area);
    let bar = bar(&mut h);
    h.press(if cfg!(target_os = "macos") {
        "cmd-shift-j"
    } else {
        "ctrl-shift-j"
    });
    assert!(entry_has_focus(&mut h, &bar, second));
    h.press(number_key(1));
    assert!(view_has_focus(&mut h, &area, first));

    focus_entry(&mut h, &bar, second);
    tap(&mut h, "escape");
    assert!(entry_has_focus(&mut h, &bar, second));
    h.finish();
}

#[test]
fn an_ended_session_is_not_named_by_a_number_given_out_again() {
    hook_beside_this_test();
    let mut h = Harness::new("bar-number-reuse");
    let workspace = h.open_workspace();
    let area = area(&mut h);
    let settings = Settings {
        agent_command: format!("\"{}\"", fake_claude(&h).display()),
        playwright_mcp_command: String::new(),
        ..Settings::load_from(&h.dirs).expect("settings")
    };
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            a.set_context(workspace, settings);
            a.start(MAIN_WINDOW, Launch::Claude, None, cx);
        });
    });
    h.wait_for("the Session", |h| {
        area.read_with(&h.cx, |a, _| {
            a.active_terminal(MAIN_WINDOW).is_some() && !a.sessions().is_empty()
        })
    });
    let (id, t) = active(&mut h, &area);
    wait_agent(&mut h, &t);
    let session = area.read_with(&h.cx, |a, _| a.sessions()[0].id.clone());
    area.read_with(&h.cx, |a, _| assert_eq!(a.session_name(&session), "1"));
    h.cx.update(|cx| area.update(cx, |a, cx| a.close_tab_now(id, cx)));
    h.settle();
    let next = shell_tab(&mut h, &area);
    area.read_with(&h.cx, |a, _| {
        assert_eq!(a.numbers().get(next), Some(1));
        assert_eq!(a.session_terminal(&session), None);
        assert_eq!(
            a.session_name(&session),
            kiln_core::session::short_id(&session)
        );
    });
    h.finish();
}
