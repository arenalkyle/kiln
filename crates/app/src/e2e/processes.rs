//! A server started in a terminal and forgotten: the status bar says so, and two clicks find
//! and stop it. The server is this test binary running [`listener`].

use std::net::TcpListener;
use std::time::Duration;

use gpui::{Bounds, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, PlatformInput, point, px};
use kiln_core::windows::MAIN_WINDOW;

use super::sessions::{active, area, screen_rows};
use super::{Harness, neutral_shell};
use crate::processes_panel::Entry as _;
use crate::session_bar::Launch;

const PRINTED: &str = "LISTENING ";

/// Not a test: the server of the test below. It ends by itself, so a failed test leaves
/// nothing behind for long.
#[test]
#[ignore = "the server of a_forgotten_server_is_found_and_stopped_in_two_clicks"]
fn listener() {
    let server = TcpListener::bind("127.0.0.1:0").expect("a port");
    println!(
        "\n{PRINTED}{}",
        server.local_addr().expect("an address").port()
    );
    std::thread::sleep(Duration::from_secs(75));
}

fn click(h: &mut Harness, bounds: Bounds<Pixels>) {
    let position = point(bounds.left() + px(8.0), bounds.center().y);
    for input in [
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..MouseDownEvent::default()
        }),
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..MouseUpEvent::default()
        }),
    ] {
        h.update(|window, cx| {
            window.dispatch_event(input, cx);
        });
        h.settle();
    }
}

#[test]
fn a_forgotten_server_is_found_and_stopped_in_two_clicks() {
    let mut h = Harness::new("processes");
    h.open_workspace();
    let area = area(&mut h);
    h.cx.update(|cx| {
        area.update(cx, |a, cx| a.start(MAIN_WINDOW, Launch::Shell, None, cx));
    });
    h.wait_for("the shell's tab", |h| {
        area.read_with(&h.cx, |a, _| a.active_terminal(MAIN_WINDOW).is_some())
    });
    let (_, t) = active(&mut h, &area);
    let exe = std::env::current_exe().expect("this binary");
    let call = if neutral_shell().program.contains("powershell")
        || neutral_shell().program.contains("pwsh")
    {
        "& "
    } else {
        ""
    };
    let command = format!(
        "{call}\"{}\" --exact e2e::processes::listener --ignored --nocapture\r",
        exe.display()
    );
    h.wait_for("the shell's prompt", |_| {
        screen_rows(&t).iter().any(|r| !r.trim().is_empty())
    });
    t.write_user(command.as_bytes());
    let mut port = 0;
    h.wait_for("the server's port", |_| {
        port = screen_rows(&t)
            .iter()
            .find_map(|r| r.trim().strip_prefix(PRINTED)?.parse().ok())
            .unwrap_or(0);
        port != 0
    });

    let window = h
        .view
        .read_with(&h.cx, |v, _| v.main_window().cloned())
        .expect("main window");
    let ticker = window.read_with(&h.cx, |w, _| w.ticker().clone());
    let panel = ticker.read_with(&h.cx, |t, _| t.processes_panel().clone());
    h.wait_for("the button", |h| {
        area.read_with(&h.cx, |a, _| a.left_running().count() == 1)
            && ticker.read_with(&h.cx, |t, _| t.painted("running").is_some())
    });
    h.settle();
    let button = ticker
        .read_with(&h.cx, |t, _| t.painted("running"))
        .expect("the button");
    click(&mut h, button);
    assert!(panel.read_with(&h.cx, |p, _| p.is_open()));
    let mut key = None;
    h.wait_for("the server's row with its port", |h| {
        key = panel.read_with(&h.cx, |p, cx| {
            let row = p.rows(cx).into_iter().find(|r| r.ports.contains(&port))?;
            p.painted_stop(row.key)?;
            Some(row.key)
        });
        key.is_some()
    });
    h.settle();
    let key = key.expect("the row");
    let number = panel.read_with(&h.cx, |p, cx| p.rows(cx)[0].session);
    assert_eq!(number, Some(1));
    assert!(area.read_with(&h.cx, |a, _| {
        a.left_running()
            .entries()
            .iter()
            .all(|(l, _)| l.key() == key)
    }));
    let stop = panel
        .read_with(&h.cx, |p, _| p.painted_stop(key))
        .expect("its Stop");
    click(&mut h, stop);
    h.wait_for("the server to be gone from the list", |h| {
        area.read_with(&h.cx, |a, _| a.left_running().count() == 0)
    });
    assert!(TcpListener::bind(("127.0.0.1", port)).is_ok());
    h.wait_for("the list to close", |h| {
        !panel.read_with(&h.cx, |p, _| p.is_open())
    });
}
