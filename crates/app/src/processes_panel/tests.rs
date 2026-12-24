use std::time::{Duration, UNIX_EPOCH};

use kiln_core::windows::MAIN_WINDOW;

use super::*;

#[derive(Debug, Clone, PartialEq)]
struct Fake {
    terminal: u64,
    pid: u32,
    started: u64,
    closed: bool,
}

impl Entry for Fake {
    fn key(&self) -> Key {
        let started = UNIX_EPOCH + Duration::from_secs(self.started);
        (TerminalId(self.terminal), self.pid, started)
    }

    fn closed(&self) -> bool {
        self.closed
    }

    fn command(&self) -> &str {
        "node server.js"
    }

    fn folder(&self) -> Option<&Path> {
        None
    }

    fn ports(&self) -> &[u16] {
        &[5173]
    }
}

fn fake(terminal: u64, pid: u32, started: u64, closed: bool) -> Fake {
    Fake {
        terminal,
        pid,
        started,
        closed,
    }
}

fn scan(number: u64, list: &[Fake]) -> Scan<Fake> {
    Scan {
        number,
        list: list.to_vec(),
    }
}

fn pids(running: &Running<Fake>) -> Vec<u32> {
    running.entries().iter().map(|(e, _)| e.pid).collect()
}

#[test]
fn the_button_shows_only_when_something_runs() {
    assert_eq!(button_label(0), None);
    assert_eq!(button_label(2).as_deref(), Some("2 running"));
}

#[test]
fn closed_terminals_come_first_then_session_and_age() {
    let list = [
        fake(1, 10, 100, false),
        fake(2, 20, 50, false),
        fake(3, 31, 90, true),
        fake(1, 11, 40, false),
    ];
    let entries: Vec<(&Fake, Option<&Stop>)> = list.iter().map(|e| (e, None)).collect();
    let now = UNIX_EPOCH + Duration::from_secs(165);
    let got = rows(&entries, |t| u32::try_from(t.0).ok(), now);
    let order: Vec<(u32, Option<u32>)> = got.iter().map(|r| (r.key.1, r.session)).collect();
    assert_eq!(
        order,
        [(31, Some(3)), (11, Some(1)), (10, Some(1)), (20, Some(2))]
    );
    assert_eq!(got[0].age, "1m 15s");
    assert_eq!(got[0].ports, [5173]);
}

#[test]
fn a_stopped_entry_stays_until_it_is_removed() {
    let mut running = Running::default();
    let entry = fake(1, 10, 100, false);
    running.apply(scan(1, std::slice::from_ref(&entry)));
    let key = entry.key();
    assert_eq!(running.begin_stop(key), Some(entry.clone()));
    assert_eq!(running.begin_stop(key), None, "a second press");
    running.apply(scan(2, &[]));
    assert_eq!(pids(&running), [10]);
    running.end_stop(key, Ok(()));
    assert_eq!(running.entries()[0].1, Some(&Stop::Stopped(1)));
    running.remove(key);
    assert_eq!(running.count(), 0);
}

#[test]
fn a_failed_stop_says_why_and_can_be_pressed_again() {
    let mut running = Running::default();
    let entry = fake(1, 10, 100, false);
    running.apply(scan(1, std::slice::from_ref(&entry)));
    let key = entry.key();
    running.begin_stop(key);
    running.end_stop(key, Err("it did not end".into()));
    let why = Stop::Failed("it did not end".into());
    assert_eq!(running.entries()[0].1, Some(&why));
    assert!(running.begin_stop(key).is_some());
    running.end_stop(key, Err("no".into()));
    running.apply(scan(2, &[]));
    assert_eq!(running.count(), 0, "it ended by itself");
}

#[test]
fn a_reading_begun_before_a_stop_does_not_bring_the_row_back() {
    let mut running = Running::default();
    let entry = fake(1, 10, 100, false);
    running.apply(scan(1, std::slice::from_ref(&entry)));
    running.begin_stop(entry.key());
    running.end_stop(entry.key(), Ok(()));
    running.remove(entry.key());
    running.apply(scan(2, std::slice::from_ref(&entry)));
    assert_eq!(running.count(), 0);
}

#[test]
fn an_older_reading_does_not_replace_a_newer_one() {
    let mut running = Running::default();
    running.apply(scan(2, &[]));
    assert!(!running.apply(scan(1, &[fake(1, 10, 100, false)])));
    assert_eq!(running.count(), 0);
}

#[test]
fn a_closed_terminal_keeps_its_name_and_ports_are_wanted_while_a_list_is_open() {
    let mut running: Running<Fake> = Running::default();
    running.terminal_closed(TerminalId(4), "kiln-2".into());
    assert_eq!(running.closed_name(TerminalId(4)), Some("kiln-2"));
    assert!(running.want_ports(MAIN_WINDOW, true));
    assert!(!running.want_ports(MAIN_WINDOW, true));
    assert!(running.ports_wanted());
    assert!(running.want_ports(MAIN_WINDOW, false));
    assert!(!running.ports_wanted());
}
