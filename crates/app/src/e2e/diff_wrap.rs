use std::fs;
use std::path::{Path, PathBuf};

use gpui::{
    Entity, KeyUpEvent, Keystroke, Modifiers, PlatformInput, Point, ScrollDelta, ScrollEvent,
    point, px,
};
use kiln_core::ui_state::load_diff_wrap;

use super::Harness;
use super::sessions::click;
use super::shots::{fixture, sample_repo};
use crate::diff_sidebar::{DiffSidebar, max_shift};
use crate::panel_sides::Columns;

const MAIN: &str = "src/main.rs";
const OTHER: &str = "README.md";

struct Diff {
    h: Harness,
    panel: Entity<DiffSidebar>,
    root: PathBuf,
}

fn columns(h: &Harness) -> Columns {
    h.view.read_with(&h.cx, |v, _| v.columns_for_test())
}

fn lengthen(file: &Path) {
    let mut text = fs::read_to_string(file).expect("sample file");
    text.push_str(&"a".repeat(2000));
    text.push('\n');
    fs::write(file, text).expect("long line");
}

fn diff(name: &str) -> Diff {
    let mut h = Harness::new(name);
    let ws = h.open_workspace();
    let repo = fixture(name).join("shop");
    sample_repo(&repo);
    lengthen(&repo.join(MAIN));
    lengthen(&repo.join(OTHER));
    let shell = h.fake_shell(&repo, &["$ git status --short"]);
    h.fake_edit(&ws, shell, &repo.join(MAIN));
    let view = h.view.clone();
    h.cx.update(|cx| view.update(cx, |v, cx| v.set_diff_panel_collapsed(false, cx)));
    let panel = view
        .read_with(&h.cx, |v, _| v.diff_panel().cloned())
        .expect("diff sidebar");
    h.wait_for("the changes", |h| {
        panel.read_with(&h.cx, |p, _| p.repos().iter().any(|r| r.files.len() == 3))
    });
    let root = panel.read_with(&h.cx, |p, _| p.repos()[0].root.clone());
    Diff { h, panel, root }
}

impl Diff {
    fn unfold(&mut self, path: &str) {
        let (panel, root) = (self.panel.clone(), self.root.clone());
        self.h
            .cx
            .update(|cx| panel.update(cx, |p, cx| p.toggle_file(&root, path, cx)));
        self.h.wait_for("the patch", |h| {
            panel.read_with(&h.cx, |p, _| p.rows_of(&root, path) > 0)
        });
    }

    fn focus(&mut self) {
        let panel = self.panel.clone();
        self.h.update(|window, cx| {
            let focus = panel.read(cx).focus_handle().clone();
            window.focus(&focus, cx);
        });
        self.h.settle();
    }

    fn offset(&self, path: &str) -> f32 {
        self.panel
            .read_with(&self.h.cx, |p, _| p.offset(&self.root, path))
    }

    fn rows_of(&self, path: &str) -> usize {
        self.panel
            .read_with(&self.h.cx, |p, _| p.rows_of(&self.root, path))
    }

    fn advance(&self) -> f32 {
        self.panel.read_with(&self.h.cx, |p, _| p.advance())
    }

    fn activate(&mut self) {
        self.h.press("enter");
        self.h.update(|window, cx| {
            let keystroke = Keystroke::parse("enter").expect("keystroke");
            window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
        });
        self.h.settle();
    }

    fn line_of(&self, path: &str) -> Point<gpui::Pixels> {
        self.panel
            .read_with(&self.h.cx, |p, _| p.line_centre(&self.root, path))
            .expect("a shown line")
    }

    fn wheel(&mut self, at: Point<gpui::Pixels>, x: f32, y: f32, shift: bool) {
        self.h.update(|window, cx| {
            window.dispatch_event(
                PlatformInput::Scroll(ScrollEvent {
                    position: at,
                    delta: ScrollDelta::Pixels(point(px(x), px(y))),
                    modifiers: Modifiers {
                        shift,
                        ..Modifiers::default()
                    },
                    ..ScrollEvent::default()
                }),
                cx,
            );
        });
        self.h.settle();
    }
}

#[test]
fn a_long_line_can_be_read_to_its_end() {
    let mut d = diff("diff-wrap-end");
    let before = columns(&d.h);
    d.unfold(MAIN);
    d.focus();
    let mut last = -1.0;
    for _ in 0..600 {
        d.h.press("right");
        let now = d.offset(MAIN);
        if now == last {
            break;
        }
        last = now;
    }
    let cell = d
        .panel
        .read_with(&d.h.cx, |p, _| p.cell(&d.root, MAIN))
        .expect("a measured list");
    let limit = max_shift(2000, d.advance(), cell);
    assert!(d.offset(MAIN) > 0.0);
    assert!((d.offset(MAIN) - limit).abs() < 0.1);
    assert_eq!(columns(&d.h), before);
}

#[test]
fn each_file_keeps_its_own_offset() {
    let mut d = diff("diff-wrap-own");
    d.unfold(OTHER);
    d.unfold(MAIN);
    d.focus();
    d.h.press("right");
    assert!(d.advance() > 0.0);
    assert!((d.offset(MAIN) - 8.0 * d.advance()).abs() < 0.1);
    assert_eq!(d.offset(OTHER), 0.0);
    d.h.press("home");
    assert_eq!(d.offset(MAIN), 0.0);
}

#[test]
fn the_wheel_and_a_click_reach_the_file_under_them() {
    let mut d = diff("diff-wrap-wheel");
    d.unfold(MAIN);
    let at = d.line_of(MAIN);
    d.wheel(at, -16.0, 0.0, false);
    assert_eq!(d.offset(MAIN), 16.0);
    d.wheel(at, 0.0, -16.0, true);
    assert_eq!(d.offset(MAIN), 32.0);
    d.wheel(at, 100.0, 0.0, false);
    assert_eq!(d.offset(MAIN), 0.0);
    assert_eq!(d.line_of(MAIN), at, "the list did not scroll");

    d.unfold(OTHER);
    let (panel, root) = (d.panel.clone(), d.root.clone());
    d.h.cx
        .update(|cx| panel.update(cx, |p, cx| p.toggle_file(&root, MAIN, cx)));
    d.unfold(MAIN);
    let at = d.line_of(OTHER);
    click(&mut d.h, at);
    d.h.press("right");
    assert!(d.offset(OTHER) > 0.0);
    assert_eq!(d.offset(MAIN), 0.0);
}

#[test]
fn wrap_shows_the_whole_line_and_is_remembered() {
    let mut d = diff("diff-wrap-on");
    let before = columns(&d.h);
    d.unfold(MAIN);
    let rows = d.rows_of(MAIN);
    d.focus();
    d.h.press("right");
    assert!(d.offset(MAIN) > 0.0);

    d.h.press("tab");
    d.activate();
    let dirs = d.h.dirs.clone();
    d.h.wait_for("the saved choice", |_| load_diff_wrap(&dirs));
    assert!(d.rows_of(MAIN) > rows);
    assert_eq!(d.offset(MAIN), 0.0);
    assert_eq!(columns(&d.h), before);

    d.activate();
    d.h.wait_for("the choice taken back", |_| !load_diff_wrap(&dirs));
    assert_eq!(d.rows_of(MAIN), rows);
}
