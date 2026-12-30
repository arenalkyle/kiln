//! The folding trial (ADR-0034): a real Claude Code against the stand-in model of
//! `fold_api.py`, in a Kiln terminal with folding on. Run by hand, never in CI:
//!
//! 1. An empty folder `T` with `T/config/.claude.json` (onboarding done, `T/work` trusted),
//!    `T/config/settings.json` (allow `Bash(seq:*)`, `Write`, `Edit`, `Agent`) and `T/work`.
//! 2. In `T/work`: `python <repo>/crates/app/src/e2e/fold_api.py T/port`.
//! 3. `KILN_FOLD_TRIAL=T CLAUDE_CONFIG_DIR=T/config ANTHROPIC_AUTH_TOKEN=dummy
//!    ANTHROPIC_BASE_URL=http://127.0.0.1:<port>`, then
//!    `cargo test -p kiln-app --bin kiln-desktop folding_trial -- --ignored --nocapture`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{Entity, MouseButton, MouseDownEvent, PlatformInput, point, px};
use kiln_core::layout::TabSpec;
use kiln_core::terminal::TerminalHandle;
use kiln_core::terminal::fold::{self, FoldRow};
use kiln_core::terminal::prompt_box::prompt_area;

use super::Harness;
use crate::terminal_view::{Folding, TerminalView};

/// Text that no folded part may ever hide: answers, edits, dialogs, prompts.
const NEVER_HIDDEN: [&str; 6] = [
    "ANSWERROW",
    "EDITROW",
    "Do you want",
    "Which colour",
    "❯",
    "Esc to",
];

struct Trial {
    h: Harness,
    view: Entity<TerminalView>,
    term: TerminalHandle,
    folding: Rc<RefCell<Folding>>,
    log: String,
    failed: Vec<String>,
}

impl Trial {
    /// Every line, from the top of the scrollback.
    fn lines(&self) -> Vec<(i32, String)> {
        self.term.with_model(|m| {
            let top = -(m.history_size() as i32);
            (top..m.size().lines as i32)
                .map(|l| (l, m.line_text(l)))
                .collect()
        })
    }

    fn text(&self) -> String {
        let lines: Vec<String> = self.lines().into_iter().map(|(_, t)| t).collect();
        lines.join("\n")
    }

    /// The pane as Kiln drew it last.
    fn pane(&self) -> Vec<String> {
        let rows = self.folding.borrow().rows.clone();
        self.term.with_model(|m| {
            rows.iter()
                .map(|r| match r {
                    Some(FoldRow::Line(l)) => m.line_text(*l),
                    Some(FoldRow::More { hidden, .. }) => format!("     … +{hidden} lines"),
                    Some(FoldRow::Edge { up, more, .. }) => {
                        format!("{} {more} more", if *up { "↑" } else { "↓" })
                    }
                    None => String::new(),
                })
                .collect()
        })
    }

    /// What must hold on every frame, whatever Claude is doing.
    fn check(&mut self, when: &str) {
        let rows = self.folding.borrow().rows.clone();
        let found = self.term.with_model(|m| {
            let mut found = Vec::new();
            for part in fold::parts(m) {
                for l in part.lines.clone().skip(part.keep) {
                    let text = m.line_text(l);
                    if NEVER_HIDDEN.iter().any(|n| text.contains(n)) {
                        found.push(format!("hidden: {text}"));
                    }
                }
            }
            // Scrolled up, Kiln pins the prompt area over the rows instead.
            let live = !rows.is_empty() && m.display_offset() == 0;
            if let Some(area) = prompt_area(m).filter(|_| live) {
                let want: Vec<_> = area.map(|l| Some(FoldRow::Line(l as i32))).collect();
                if !rows.ends_with(&want) {
                    found.push("the prompt area or dialog is not on the bottom edge".into());
                }
            }
            found
        });
        for f in found {
            let f = format!("{when}: {f}");
            if !self.failed.contains(&f) {
                self.failed.push(f);
            }
        }
    }

    /// Draws and checks until `done`, or for `limit`.
    fn watch(&mut self, when: &str, limit: Duration, done: impl Fn(&str) -> bool) -> bool {
        let end = Instant::now() + limit;
        loop {
            self.view
                .update(&mut self.h.cx, |v, cx| v.output_arrived(cx));
            self.h.settle();
            self.check(when);
            if done(&self.text()) {
                return true;
            }
            if Instant::now() > end {
                self.failed.push(format!("{when}: never appeared"));
                self.record(when);
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn until(&mut self, when: &str, needle: &str) -> bool {
        self.watch(when, Duration::from_secs(60), |t| t.contains(needle))
    }

    fn pause(&mut self, when: &str, seconds: u64) {
        let end = Instant::now() + Duration::from_secs(seconds);
        self.watch(when, Duration::from_secs(seconds + 5), |_| {
            Instant::now() >= end
        });
    }

    fn say(&mut self, what: &str) {
        self.term.write(what.as_bytes());
        self.pause("typing", 1);
        self.term.write(b"\r");
    }

    fn record(&mut self, label: &str) {
        let pane = self.pane();
        self.log
            .push_str(&format!("\n=== {label}\n{}\n", pane.join("\n")));
    }

    /// Waits, and says yes to a permission prompt if one is up: Claude Code ignores a key
    /// pressed as the prompt appears.
    fn approve(&mut self, when: &str) {
        self.pause(when, 3);
        if self.pane().iter().any(|r| r.contains("Do you want")) {
            self.record(&format!("{when}: permission prompt"));
            self.term.write(b"\r");
        }
    }

    /// Clicks pane row `row`.
    fn click(&mut self, row: usize) {
        let (x, y, ch) = self.view.read_with(&self.h.cx, |v, _| {
            let (y, ch) = v.rows_at();
            (v.origin_x(), y, ch)
        });
        let at = point(x + px(40.0), y + px((row as f32 + 0.5) * ch));
        super::scroll::down(&mut self.h, at);
        super::scroll::up(&mut self.h, at);
        self.pause("click", 1);
    }

    /// Scrollback and screen, in full, with the parts found in them.
    fn dump(&mut self, label: &str) {
        let parts = self.term.with_model(|m| fold::parts(m));
        let text = self.text();
        self.log
            .push_str(&format!("\n=== {label}: all lines\n{text}\n{parts:?}\n"));
    }
}

fn shown_of(pane: &[String], text: &str) -> usize {
    pane.iter().filter(|r| r.contains(text)).count()
}

#[test]
fn a_click_opens_a_part_a_drag_and_a_double_click_leave_it() {
    let mut h = Harness::new("fold-click");
    h.open_workspace();
    let (view, term) = super::scroll::open(&mut h, None);
    term.set_claude_seen(true);
    term.set_full_output();
    let output: String = (2..=8).map(|i| format!("     {i}\r\n")).collect();
    let text = format!("\x1b[H\x1b[2J\x1b[3J● Bash(seq)\r\n  ⎿  1\r\n{output}❯ next");
    super::scroll::feed(&mut h, &view, &term, &text);
    let more = |h: &Harness| {
        view.read_with(&h.cx, |v, _| {
            v.folding
                .borrow()
                .rows
                .iter()
                .position(|r| matches!(r, Some(FoldRow::More { .. })))
        })
    };
    let row = more(&h).expect("folded");
    let (top, height) = view.read_with(&h.cx, |v, _| v.rows_at());
    let left = view.read_with(&h.cx, |v, _| v.gutter()).left() - px(100.0);
    let y = |row: usize| {
        let row = u16::try_from(row).expect("a row of the pane");
        top + px(height * (f32::from(row) + 0.5))
    };
    let on = point(left, y(row));
    let press = |h: &mut Harness, clicks: usize| {
        let button = MouseButton::Left;
        super::scroll::send(
            h,
            PlatformInput::MouseDown(MouseDownEvent {
                button,
                position: on,
                click_count: clicks,
                ..MouseDownEvent::default()
            }),
        );
        super::scroll::up(h, on);
    };

    super::scroll::down(&mut h, on);
    super::scroll::drag_to(&mut h, point(left, y(0)));
    super::scroll::drag_to(&mut h, on);
    super::scroll::up(&mut h, on);
    assert_eq!(more(&h), Some(row), "a drag opens nothing");
    press(&mut h, 1);
    assert_eq!(more(&h), None, "a click opens");
    press(&mut h, 1);
    assert_eq!(more(&h), Some(row), "a second click folds");
    press(&mut h, 1);
    press(&mut h, 2);
    assert_eq!(more(&h), Some(row), "a double click leaves the part");
}

#[test]
fn a_box_takes_the_wheel_and_its_edge_and_find_opens_it() {
    let mut h = Harness::new("fold-box");
    h.open_workspace();
    let (view, term) = super::scroll::open(&mut h, None);
    term.set_claude_seen(true);
    term.set_full_output();
    let output: String = (2..=200).map(|i| format!("     n{i}\r\n")).collect();
    let text = format!("\x1b[H\x1b[2J\x1b[3J● Bash(seq)\r\n  ⎿  n1\r\n{output}● done\r\n❯ next");
    super::scroll::feed(&mut h, &view, &term, &text);
    let rows = |h: &Harness| view.read_with(&h.cx, |v, _| v.folding.borrow().rows.clone());
    let edge = |h: &Harness, upper: bool| {
        rows(h).iter().enumerate().find_map(|(at, r)| match r {
            Some(FoldRow::Edge { up, more, .. }) if *up == upper => Some((at, *more)),
            _ => None,
        })
    };
    let (top, height) = view.read_with(&h.cx, |v, _| v.rows_at());
    let left = view.read_with(&h.cx, |v, _| v.gutter()).left() - px(100.0);
    let on = |row: usize| {
        let row = u16::try_from(row).expect("a row of the pane");
        point(left, top + px(height * (f32::from(row) + 0.5)))
    };
    let click = |h: &mut Harness, row: usize| {
        super::scroll::down(h, on(row));
        super::scroll::up(h, on(row));
    };
    let folded = rows(&h)
        .iter()
        .position(|r| matches!(r, Some(FoldRow::More { .. })))
        .expect("folded");
    click(&mut h, folded);
    let text_rows = |h: &Harness| {
        let (upper, lower) = (edge(h, true).expect("up"), edge(h, false).expect("down"));
        lower.0 - upper.0 - 1
    };
    let tall = text_rows(&h);
    let upper = edge(&h, true).expect("a box").0;
    super::scroll::wheel(&mut h, on(upper + 1), -3.0, false);
    assert_eq!(edge(&h, true), Some((upper, 3)), "the wheel moves the box");
    assert_eq!(term.with_model(|m| m.display_offset()), 0);

    let lower = edge(&h, false).expect("a box").0;
    super::scroll::down(&mut h, on(lower));
    super::scroll::drag_to(&mut h, on(lower - 3));
    super::scroll::up(&mut h, on(lower - 3));
    assert_eq!(text_rows(&h), tall - 3, "the edge is dragged, not clicked");

    let lower = edge(&h, false).expect("a box").0;
    click(&mut h, lower);
    assert_eq!(edge(&h, false), None, "a click on the edge folds");

    h.press(super::find::FIND);
    h.type_text("n150");
    let shows = rows(&h).iter().any(|r| {
        matches!(r, Some(FoldRow::Line(l)) if term.with_model(|m| m.line_text(*l)).ends_with("n150"))
    });
    assert!(shows, "the hit's part opens at it");
}

#[test]
#[ignore = "needs a real Claude Code and the stand-in model: see the module comment"]
fn folding_trial() {
    let Some(trial) = std::env::var_os("KILN_FOLD_TRIAL").map(PathBuf::from) else {
        eprintln!("skipped: KILN_FOLD_TRIAL is not set");
        return;
    };
    // Never the real account or a real model.
    let var = |k: &str| std::env::var(k).unwrap_or_default();
    assert!(PathBuf::from(var("CLAUDE_CONFIG_DIR")).starts_with(&trial));
    assert!(var("ANTHROPIC_BASE_URL").starts_with("http://127.0.0.1:"));
    assert_eq!(var("ANTHROPIC_AUTH_TOKEN"), "dummy");
    let claude = std::env::home_dir()
        .map(|h| h.join(".local/bin/claude"))
        .map(|p| p.with_extension(std::env::consts::EXE_EXTENSION))
        .filter(|p| p.is_file());
    let Some(claude) = claude else {
        eprintln!("skipped: no Claude Code");
        return;
    };

    let mut h = Harness::new("fold-trial");
    h.open_workspace();
    let area = super::sessions::area(&mut h);
    h.cx.update(|cx| area.update(cx, |a, _| a.claude_held = true));
    let spec = TabSpec {
        title: "claude".into(),
        program: Some(claude.display().to_string()),
        args: vec!["--settings".into(), r#"{"verbose":true}"#.into()],
        cwd: Some(trial.join("work")),
        ..TabSpec::default()
    };
    let (view, term) = super::scroll::open(&mut h, Some(spec));
    term.set_claude_seen(true);
    term.set_full_output();
    let folding = view.update(&mut h.cx, |v, _| v.folding.clone());
    let mut t = Trial {
        h,
        view,
        term,
        folding,
        log: String::new(),
        failed: Vec::new(),
    };
    t.until("start", "❯");
    t.pause("start", 3);

    // Streaming, two identical commands, an edit and a 20-row answer.
    t.say("PLANTWO");
    if t.until("streaming", "ANSWERROW 20") {
        t.pause("streaming", 3);
        t.record("streaming, folded");
        t.dump("two commands");
        if !t.text().contains("EDITROW four") {
            t.failed.push("edit: no edit rows on the screen".into());
        }
        clicks(&mut t);
    }

    t.say("PLANPERM");
    if t.until("permission", "Do you want") {
        t.pause("permission", 2);
        t.record("permission prompt");
        t.term.write(b"\r");
        t.until("permission", "PERMDONE");
    }

    t.say("PLANASK");
    if t.until("question", "Which colour") {
        t.pause("question", 2);
        t.record("question");
        t.term.write(b"\r");
        t.until("question", "ASKDONE");
    }

    t.say("PLANTALL");
    t.approve("tall command");
    t.pause("tall command", 3);
    t.record("tall command, running");
    if t.until("tall command", "TALLDONE") {
        t.pause("tall command", 2);
        t.record("tall command, done");
        t.dump("tall command");
    }

    t.say("PLANSUB");
    t.approve("sub-agent");
    t.pause("sub-agent", 5);
    t.record("sub-agent list");
    t.dump("sub-agent");
    if t.until("sub-agent", "SUBDONE") {
        t.pause("sub-agent", 3);
        t.record("sub-agent, done");
    }

    std::fs::write(trial.join("trial.log"), &t.log).expect("log");
    t.term.kill();
    assert!(t.failed.is_empty(), "FAIL\n{}", t.failed.join("\n"));
}

/// Opening the second of two identical commands' output shows its lines and leaves the first.
fn clicks(t: &mut Trial) {
    let summaries = |t: &Trial| {
        t.folding
            .borrow()
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| match r {
                Some(FoldRow::More { head, hidden }) if *hidden == 37 => Some((i, *head)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    // Up until both are above the pinned prompt.
    for _ in 0..60 {
        let outputs = summaries(t);
        let rows = t.folding.borrow().rows.len();
        if outputs.len() == 2 && outputs[1].0 < rows / 3 {
            break;
        }
        t.term.with_model(|m| m.scroll_lines(2));
        t.pause("scrolling", 0);
    }
    let before = t.pane();
    t.record("scrolled to the two commands");
    let outputs = summaries(t);
    if outputs.len() != 2 {
        let n = outputs.len();
        t.failed.push(format!(
            "click: {n} folded outputs of +37 on the pane, not 2"
        ));
        return;
    }
    let (row, second) = outputs[1];
    let first = outputs[0].1;
    t.click(row);
    t.record("second output open");
    let rows = t.folding.borrow().rows.clone();
    // The clicked row stays put and now shows the first line that was hidden.
    let opened = rows.get(row) == Some(&Some(FoldRow::Line(second + 3)))
        && !summaries(t).iter().any(|s| s.1 == second);
    let other = rows.contains(&Some(FoldRow::Line(first + 3)));
    let kept = rows
        .iter()
        .any(|r| matches!(r, Some(FoldRow::More { head, .. }) if *head == first));
    if !opened || other || !kept {
        t.failed.push(format!(
            "click: opened {opened}, first open {other}, first summary kept {kept}"
        ));
    }
    t.click(row);
    t.record("second output folded again");
    if t.pane() != before {
        t.failed
            .push("click: folding again did not restore the pane".into());
    }
    t.term.with_model(|m| m.scroll_to_bottom());
    t.pause("scrolling", 0);
    let answer = shown_of(&t.pane(), "ANSWERROW");
    // As many of the 20 as the pane holds; none may be in a part (see `check`).
    if answer == 0 {
        t.failed.push("click: no answer row on the pane".into());
    }
}
