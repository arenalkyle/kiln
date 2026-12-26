//! Answering a Decision card with the keyboard (ADR-0014), through the real panel: what is sent,
//! what is queued for the agent, and what a card put aside does to the count. A pull request
//! card against a fake GitHub, and a card replaced while its text is typed.

use std::ops::Range;
use std::sync::{Arc, Mutex};

use gpui::{
    Entity, KeyDownEvent, KeyUpEvent, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PlatformInput, point, px,
};
use gpui_component::{Theme, ThemeMode};
use kiln_core::Workspace;
use kiln_core::cards::{Card, CardKind, CardOption, CardStore, DECISION_META};
use kiln_core::decide::REPLACED;
use kiln_core::github::{Checks, GhResult, GitHub, MergeMethod, NewPr, PrRef, PrState, PrView};
use kiln_core::pr_card::{self, PrFacts};
use kiln_core::proposals::{self, Kind, Outcome};
use kiln_core::result_record::{Part, PartState, Picture, ResultRecord};
use kiln_core::review::deliver::DeliveryStore;
use kiln_core::session::{Binding, SessionId, SessionRecord, SessionState, workspace_key_of};
use kiln_core::ticket::{TicketId, create_ticket};
use kiln_core::time::OffsetDateTime;
use serde_json::json;

use super::Harness;
use super::card_text::sweep;
use super::sessions::{area, click};
use super::status_bar::claude_with_usage;
use crate::cards_model::{PanelTarget, open_counts};
use crate::cards_panel::{CardCmd, CardsPanel, PANEL_WIDTH, UserConfig};
use crate::terminal_area::PrLinks;
use crate::wide_view::Shot;

/// A GitHub with one pull request, which merging ends.
#[derive(Default)]
pub(super) struct FakeGitHub {
    pub(super) merged: Mutex<Vec<String>>,
    pub(super) closed: std::sync::atomic::AtomicBool,
}

impl GitHub for FakeGitHub {
    fn view(&self, _: &PrRef) -> GhResult<PrView> {
        let merged = !self.merged.lock().expect("lock").is_empty();
        Ok(PrView {
            title: "Add a backoff to the retry loop".to_owned(),
            state: if merged {
                PrState::Merged
            } else {
                PrState::Open
            },
            base: "main".to_owned(),
            head: "abc123".to_owned(),
            added: 42,
            removed: 7,
            files: 3,
            unmergeable: false,
        })
    }

    fn checks(&self, _: &PrRef) -> GhResult<Checks> {
        Ok(Checks {
            passed: 3,
            failed: 0,
            pending: 0,
        })
    }

    fn create(&self, _: &NewPr) -> GhResult<PrRef> {
        unreachable!("a card opens no pull request")
    }

    fn edit_base(&self, _: &PrRef, _: &str) -> GhResult<()> {
        unreachable!("a card moves no base")
    }

    fn merge_method(&self, _: &str) -> GhResult<MergeMethod> {
        Ok(MergeMethod::Squash)
    }

    fn merge(&self, _: &PrRef, _: MergeMethod, head: &str) -> GhResult<()> {
        self.merged.lock().expect("lock").push(head.to_owned());
        Ok(())
    }

    fn close(&self, _: &PrRef) -> GhResult<()> {
        self.closed.store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
}

/// Lets go of `key`; a harness press is only the key going down.
fn release(h: &mut Harness, key: &'static str) {
    let up = PlatformInput::KeyUp(KeyUpEvent {
        keystroke: Keystroke::parse(key).expect("key"),
    });
    h.update(|window, cx| window.dispatch_event(up, cx));
    h.settle();
}

/// `M` once waits; `M` again merges. The screenshots are of the open card, in both themes.
#[test]
fn a_pull_request_card_is_merged_with_m_twice() {
    let mut h = Harness::new("card-pr");
    let ws = h.open_workspace();
    let github = Arc::new(FakeGitHub::default());
    h.cx.update(|cx| {
        cx.default_global::<PrLinks>().github = Some(github.clone());
    });
    let facts = PrFacts {
        repo: "owner/sample".to_owned(),
        number: 7,
        title: "Add a backoff to the retry loop".to_owned(),
        base: "main".to_owned(),
        head: "abc123".to_owned(),
        added: 42,
        removed: 7,
        files: 3,
        checks: Checks {
            passed: 3,
            failed: 0,
            pending: 0,
        },
        ..PrFacts::default()
    };
    let mut card = pr_card::new_card(workspace_key_of(&ws), &facts);
    card.id = "sample-card-pr".to_owned();
    card.created = OffsetDateTime::now_utc() - kiln_core::time::Duration::seconds(5 * 60 + 30);
    card.answer = Some("Failed requests now wait longer before each retry.".to_owned());
    raise(&mut h, &[card]);

    h.screenshot_pending("card-pr");
    h.update(|window, cx| Theme::change(ThemeMode::Light, Some(window), cx));
    h.settle();
    h.screenshot_pending("card-pr-light");

    let window = h
        .view
        .read_with(&h.cx, |v, _| v.main_window().cloned())
        .expect("main window");
    let panel = window.read_with(&h.cx, |w, _| w.cards_panel().clone());
    h.update(|window, cx| {
        panel.update(cx, |p, pcx| p.focus_card("sample-card-pr", window, pcx));
    });
    h.settle();
    h.press("enter");
    release(&mut h, "enter");
    // The Session of this card is not known, so Chat fails and marks nothing.
    h.press("c");
    assert!(panel.read_with(&h.cx, |p, cx| !p.views(cx)[0].chatting));
    h.press("m");
    release(&mut h, "m");
    // Keys that are held down are no second press.
    for key in ["m", "enter"] {
        let held = PlatformInput::KeyDown(KeyDownEvent {
            keystroke: Keystroke::parse(key).expect("key"),
            is_held: true,
            prefer_character_input: false,
        });
        h.update(|window, cx| window.dispatch_event(held, cx));
        h.settle();
    }
    assert!(github.merged.lock().expect("lock").is_empty());

    // Closing the panel forgets the first press.
    let area = area(&mut h);
    for open in [false, true] {
        h.cx.update(|cx| area.update(cx, |a, cx| a.set_cards_open(open, cx)));
        h.settle();
    }
    h.update(|window, cx| {
        panel.update(cx, |p, pcx| p.focus_card("sample-card-pr", window, pcx));
    });
    h.settle();
    h.press("enter");
    assert!(github.merged.lock().expect("lock").is_empty());

    // A held key as X11 sends it: more presses, none marked as held, and no release.
    for key in ["m", "m", "m", "enter"] {
        h.press(key);
    }
    assert!(github.merged.lock().expect("lock").is_empty());
    release(&mut h, "m");
    h.press("m");
    h.wait_for("the merge", |h| !stored(h, "sample-card-pr").is_open());
    assert_eq!(*github.merged.lock().expect("lock"), ["abc123"]);
    let done = stored(&h, "sample-card-pr").resolved.expect("resolved");
    assert_eq!(done.option_key, pr_card::MERGE);
    h.finish();
}

#[test]
fn a_card_replaced_while_text_is_typed_keeps_the_text() {
    let mut h = Harness::new("card-replaced");
    let ws = h.open_workspace();
    let old = agent_card(&ws, "card-old", "Add the backoff now?", 9);
    let mut new = old.clone();
    new.id = "card-new".to_owned();
    new.title = "Add the backoff and a limit now?".to_owned();
    raise(&mut h, &[old]);
    let area = area(&mut h);
    for _ in 0..3 {
        h.press("tab");
    }
    h.type_text("keep it small");

    let store = CardStore::new(h.dirs.cards_file());
    store.append_created(&new).expect("card");
    store
        .append_resolved("card-old", REPLACED, OffsetDateTime::now_utc())
        .expect("replaced");
    h.wait_for("the new card", |h| {
        area.read_with(&h.cx, |a, _| {
            a.cards().iter().any(|c| c.id == "card-new" && c.is_open())
        })
    });
    h.settle();
    h.press(if cfg!(target_os = "macos") {
        "cmd-enter"
    } else {
        "ctrl-enter"
    });
    h.wait_for("the answer", |h| !stored(h, "card-new").is_open());
    let answer = stored(&h, "card-new").resolved.expect("resolved");
    assert_eq!(answer.text.as_deref(), Some("keep it small"));
    h.finish();
}

/// An agent's question with two options, raised `minutes` ago.
///
/// At `card.created`: Half a minute past, so that the age shown holds while the test runs.
pub(super) fn agent_card(ws: &Workspace, id: &str, question: &str, minutes: i64) -> Card {
    let mut card = Card::new(CardKind::Decision, question, workspace_key_of(ws));
    card.id = id.to_owned();
    card.created =
        OffsetDateTime::now_utc() - kiln_core::time::Duration::seconds(minutes * 60 + 30);
    card.session = Some(SessionId::parse("sample-session-1").expect("Session ID"));
    card.meta = json!({"type": DECISION_META});
    card.answer = Some("Keep the fixed wait until the new limit has run for a week.".to_owned());
    let option = |key: &str, label: &str, gives: &str, gets: &str, effect: &str| CardOption {
        key: key.to_owned(),
        label: label.to_owned(),
        gives: Some(gives.to_owned()),
        gets: Some(gets.to_owned()),
        effect: Some(effect.to_owned()),
        recommended: key == "1",
    };
    card.options = vec![
        option(
            "1",
            "Keep the fixed wait",
            "faster retries",
            "a simple loop",
            "The agent leaves the wait as it is.",
        ),
        option(
            "2",
            "Add the backoff now",
            "a small change",
            "fewer retries",
            "The agent adds the backoff and its test.",
        ),
    ];
    card
}

pub(super) fn raise(h: &mut Harness, cards: &[Card]) {
    let store = CardStore::new(h.dirs.cards_file());
    for card in cards {
        store.append_created(card).expect("card");
    }
    let area = area(h);
    let n = cards.len();
    h.wait_for("the cards", |h| {
        area.read_with(&h.cx, |a, _| a.cards().len() == n)
    });
    h.cx.update(|cx| area.update(cx, |a, cx| a.set_cards_open(true, cx)));
    h.settle();
}

pub(super) fn stored(h: &Harness, id: &str) -> Card {
    let log = CardStore::new(h.dirs.cards_file()).load().expect("cards");
    log.find(id).expect("card").clone()
}

/// At `h.press("enter");`: The first card has the focus. Nothing is chosen, so Enter sends nothing.
///
/// At `h.press("2");`: 2 chooses, Enter sends the choice with the typed note.
#[test]
fn a_card_is_answered_and_put_aside_with_the_keyboard() {
    let mut h = Harness::new("card-answer");
    let ws = h.open_workspace();
    let first = agent_card(&ws, "card-first", "Add the backoff now?", 9);
    let second = agent_card(&ws, "card-second", "Log each failed attempt?", 4);
    raise(&mut h, &[first, second]);
    let area = area(&mut h);
    let counts = |h: &Harness| area.read_with(&h.cx, |a, _| open_counts(a.cards()));
    let send_text = if cfg!(target_os = "macos") {
        "cmd-enter"
    } else {
        "ctrl-enter"
    };

    h.press("enter");
    assert!(stored(&h, "card-first").is_open());

    for _ in 0..3 {
        h.press("tab");
    }
    h.type_text("1l");
    h.press("escape");
    assert!(stored(&h, "card-first").is_open() && !stored(&h, "card-first").put_aside);
    assert_eq!(counts(&h), (2, 0));

    h.cx.update(|cx| area.update(cx, |a, cx| a.set_cards_open(false, cx)));
    h.settle();
    h.cx.update(|cx| area.update(cx, |a, cx| a.set_cards_open(true, cx)));
    h.settle();

    h.press("2");
    assert!(stored(&h, "card-first").is_open(), "choosing sends nothing");
    h.press("enter");
    h.wait_for("the answer", |h| !stored(h, "card-first").is_open());
    let answer = stored(&h, "card-first").resolved.expect("resolved");
    assert_eq!(answer.option_key, "2");
    assert_eq!(answer.text.as_deref(), Some("1l"));
    let queued = DeliveryStore::for_dirs(&h.dirs).load().expect("deliveries");
    assert_eq!(queued.len(), 1);
    assert!(queued[0].is_pending() && queued[0].text.contains("Note: 1l"));
    h.wait_for("the delivery state", |h| {
        area.read_with(&h.cx, |a, _| a.delivery_view("card-first").is_some())
    });
    let (notice, label) = area.read_with(&h.cx, |a, _| {
        let view = a.delivery_view("card-first").expect("delivery");
        (a.notice().map(str::to_owned), view.label)
    });
    assert_eq!(label, "Not sent yet: no Session to send it to");
    assert_eq!(notice, Some(format!("Answered. {label}.")));
    assert_eq!(counts(&h), (1, 0));

    h.cx.update(|cx| area.update(cx, |a, cx| a.set_cards_open(false, cx)));
    h.settle();
    h.cx.update(|cx| area.update(cx, |a, cx| a.set_cards_open(true, cx)));
    h.settle();
    h.press("l");
    h.wait_for("the card to be put aside", |h| {
        stored(h, "card-second").put_aside
    });
    h.wait_for("the count", |h| counts(h) == (0, 0));

    let third = agent_card(&ws, "card-third", "Say when to try again?", 1);
    CardStore::new(h.dirs.cards_file())
        .append_created(&third)
        .expect("card");
    h.wait_for("the third card", |h| counts(h) == (1, 0));
    h.cx.update(|cx| area.update(cx, |a, cx| a.set_cards_open(false, cx)));
    h.settle();
    h.cx.update(|cx| area.update(cx, |a, cx| a.set_cards_open(true, cx)));
    h.settle();
    for _ in 0..3 {
        h.press("tab");
    }
    h.type_text("after a minute");
    h.press(send_text);
    h.wait_for("the own answer", |h| !stored(h, "card-third").is_open());
    let answer = stored(&h, "card-third").resolved.expect("resolved");
    assert_eq!(answer.option_key, "other");
    assert_eq!(answer.text.as_deref(), Some("after a minute"));
    h.finish();
}

fn one_agent_card(name: &str) -> (Harness, Workspace) {
    let mut h = Harness::new(name);
    let ws = h.open_workspace();
    let card = agent_card(&ws, "card-one", "Add the backoff now?", 9);
    raise(&mut h, &[card]);
    (h, ws)
}

#[test]
fn enter_alone_sends_nothing() {
    let (mut h, _ws) = one_agent_card("card-enter-alone");
    h.press("enter");
    assert!(stored(&h, "card-one").is_open());
    h.finish();
}

#[test]
fn an_option_goes_with_its_note() {
    let (mut h, _ws) = one_agent_card("card-note");
    h.press("2");
    for _ in 0..3 {
        h.press("tab");
    }
    h.type_text("with a test");
    h.press(if cfg!(target_os = "macos") {
        "cmd-enter"
    } else {
        "ctrl-enter"
    });
    h.wait_for("the answer", |h| !stored(h, "card-one").is_open());
    let answer = stored(&h, "card-one").resolved.expect("resolved");
    assert_eq!(answer.option_key, "2");
    assert_eq!(answer.text.as_deref(), Some("with a test"));
    h.finish();
}

#[test]
fn later_puts_the_card_aside() {
    let (mut h, _ws) = one_agent_card("card-later");
    h.press("l");
    h.wait_for("the card to be put aside", |h| {
        stored(h, "card-one").put_aside
    });
    assert!(stored(&h, "card-one").is_open());
    h.finish();
}

#[test]
fn down_starts_at_the_default() {
    let mut h = Harness::new("card-arrows");
    let ws = h.open_workspace();
    let first = agent_card(&ws, "card-first", "Add the backoff now?", 9);
    let second = agent_card(&ws, "card-second", "Log each failed attempt?", 4);
    raise(&mut h, &[first, second]);
    h.press("down");
    h.press("enter");
    h.wait_for("the first answer", |h| !stored(h, "card-first").is_open());
    let answer = stored(&h, "card-first").resolved.expect("resolved");
    assert_eq!(answer.option_key, "1");

    let panel = cards_panel(&h);
    h.update(|window, cx| {
        panel.update(cx, |p, pcx| p.focus_card("card-second", window, pcx));
    });
    h.settle();
    h.press("down");
    h.press("down");
    h.press("enter");
    h.wait_for("the second answer", |h| !stored(h, "card-second").is_open());
    let answer = stored(&h, "card-second").resolved.expect("resolved");
    assert_eq!(answer.option_key, "2");
    h.finish();
}

fn texts_between(
    h: &mut Harness,
    panel: &Entity<CardsPanel>,
    share: (f32, f32),
    starts: &[f32],
    ys: Range<f32>,
) -> String {
    let size = h.update(|window, _| window.viewport_size());
    let width = panel.read_with(&h.cx, |p, _| p.width(size.width.as_f32()));
    let left = size.width.as_f32() - width;
    let (from, to) = (left + width * share.0, left + width * share.1 - 8.0);
    let drags: Vec<_> = starts
        .iter()
        .map(|in_by| (px(from + in_by), px(to)))
        .collect();
    let found = sweep(h, &drags, px(ys.start)..px(ys.end), COPY);
    let texts: Vec<String> = found.into_iter().map(|(_, text)| text).collect();
    texts.join("\n")
}

const COPY: &str = if cfg!(target_os = "macos") {
    "cmd-c"
} else {
    "ctrl-c"
};
const ALL: (f32, f32) = (0.0, 1.0);
const LEFT: (f32, f32) = (0.0, 0.5);
const RIGHT: (f32, f32) = (0.5, 1.0);
const BOXES: Range<f32> = 180.0..480.0;
const PANEL: Range<f32> = 48.0..690.0;

fn press_widen(h: &mut Harness, panel: &Entity<CardsPanel>) {
    let size = h.update(|window, _| window.viewport_size());
    let left = size.width - px(PANEL_WIDTH);
    let title_y = sweep(
        h,
        &[(left + px(40.0), size.width - px(40.0))],
        px(150.0)..px(300.0),
        COPY,
    )
    .iter()
    .find(|(_, text)| text.contains("the backoff"))
    .map(|(y, _)| *y)
    .expect("the title");
    for up_by in (10..50).step_by(8) {
        for in_by in (40..200).step_by(12) {
            click(
                h,
                point(size.width - px(in_by as f32), title_y - px(up_by as f32)),
            );
            if panel.read_with(&h.cx, |p, _| p.look().wide.is_some()) {
                return;
            }
        }
    }
    panic!("no widen button");
}

fn three_boxes(name: &str) -> (Harness, Entity<CardsPanel>) {
    let mut h = Harness::new(name);
    let ws = h.open_workspace();
    let mut card = agent_card(&ws, "card-one", "Add the backoff now?", 9);
    card.options[0].label = "Alpha option".to_owned();
    card.evidence.diff = true;
    raise(&mut h, &[card]);
    let panel = cards_panel(&h);
    (h, panel)
}

fn assert_two_columns(h: &mut Harness, panel: &Entity<CardsPanel>) {
    let right = texts_between(h, panel, RIGHT, &[100.0], BOXES);
    assert!(right.contains("option"), "{right:?}");
    let left = texts_between(h, panel, LEFT, &[40.0, 100.0], BOXES);
    assert!(!left.contains("option"), "{left:?}");
    assert!(left.contains("fixed wait"), "{left:?}");
}

#[test]
fn the_button_draws_a_wide_decision_card_in_two_columns() {
    let (mut h, panel) = three_boxes("card-columns-button");
    press_widen(&mut h, &panel);
    assert_two_columns(&mut h, &panel);
    h.finish();
}

#[test]
fn w_draws_a_wide_decision_card_in_two_columns() {
    let (mut h, panel) = three_boxes("card-columns-key");
    let narrow = texts_between(&mut h, &panel, LEFT, &[100.0], BOXES);
    assert!(narrow.contains("option"), "{narrow:?}");
    h.update(|window, cx| {
        panel.update(cx, |p, pcx| p.focus_card("card-one", window, pcx));
    });
    h.settle();
    h.press("w");
    h.settle();
    assert_two_columns(&mut h, &panel);
    h.finish();
}

fn wide_first_of_two(name: &str) -> (Harness, Entity<CardsPanel>) {
    let mut h = Harness::new(name);
    let ws = h.open_workspace();
    let first = agent_card(&ws, "card-first", "Add the backoff now?", 9);
    let second = agent_card(&ws, "card-second", "Cache the lookup?", 3);
    raise(&mut h, &[first, second]);
    let panel = cards_panel(&h);
    h.update(|window, cx| {
        panel.update(cx, |p, pcx| p.focus_card("card-first", window, pcx));
    });
    h.settle();
    h.press("w");
    h.settle();
    let wide = texts_between(&mut h, &panel, ALL, &[40.0], PANEL);
    assert!(!wide.contains("the lookup"), "{wide:?}");
    h.update(|window, cx| {
        panel.update(cx, |p, pcx| p.focus_card("card-first", window, pcx));
    });
    h.settle();
    (h, panel)
}

fn assert_narrowed(h: &mut Harness, panel: &Entity<CardsPanel>) {
    h.settle();
    assert_eq!(panel.read_with(&h.cx, |p, _| p.look().wide.clone()), None);
    let narrowed = texts_between(h, panel, ALL, &[40.0], PANEL);
    assert!(narrowed.contains("the lookup"), "{narrowed:?}");
}

#[test]
fn answering_a_wide_card_brings_the_others_back() {
    let (mut h, panel) = wide_first_of_two("card-wide-answered");
    h.press("1");
    h.press("enter");
    h.wait_for("the answer", |h| !stored(h, "card-first").is_open());
    assert_narrowed(&mut h, &panel);
    h.finish();
}

#[test]
fn a_wide_card_answered_elsewhere_brings_the_others_back() {
    let (mut h, panel) = wide_first_of_two("card-wide-elsewhere");
    h.update(|_, cx| panel.update(cx, |p, pcx| p.set_show_resolved(true, pcx)));
    h.settle();
    CardStore::new(h.dirs.cards_file())
        .append_resolved("card-first", "1", OffsetDateTime::now_utc())
        .expect("resolved");
    let terminal = area(&mut h);
    h.wait_for("the answer to arrive", |h| {
        terminal.read_with(&h.cx, |a, _| {
            a.cards()
                .iter()
                .any(|c| c.id == "card-first" && !c.is_open())
        })
    });
    assert_narrowed(&mut h, &panel);
    h.finish();
}

#[test]
fn enter_on_a_result_card_says_got_it() {
    let mut h = Harness::new("card-result");
    let ws = h.open_workspace();
    let mut card = Card::new(CardKind::Info, "Retries back off", workspace_key_of(&ws));
    card.id = "card-result".to_owned();
    card.options = vec![CardOption {
        key: "dismiss".to_owned(),
        label: "Got it".to_owned(),
        ..Default::default()
    }];
    let mut result = ResultRecord::default();
    result.content.headline = "Retries back off".to_owned();
    result.content.changed = vec!["the wait grows".to_owned()];
    card.result = Some(result);
    raise(&mut h, &[card]);
    let window = h
        .view
        .read_with(&h.cx, |v, _| v.main_window().cloned())
        .expect("main window");
    let panel = window.read_with(&h.cx, |w, _| w.cards_panel().clone());
    h.update(|window, cx| {
        panel.update(cx, |p, pcx| p.focus_card("card-result", window, pcx));
    });
    h.settle();

    h.press("enter");
    h.wait_for("the card to be resolved", |h| {
        !stored(h, "card-result").is_open()
    });
    let answer = stored(&h, "card-result").resolved.expect("resolved");
    assert_eq!(answer.option_key, "dismiss");
    h.finish();
}

#[test]
fn w_widens_and_escape_narrows() {
    let mut h = Harness::new("card-wide");
    let ws = h.open_workspace();
    let mut card = Card::new(CardKind::Info, "Retries back off", workspace_key_of(&ws));
    card.id = "card-wide".to_owned();
    let mut result = ResultRecord::default();
    result.content.headline = "Retries back off".to_owned();
    result.content.changed = vec!["the wait grows".to_owned()];
    card.result = Some(result);
    raise(&mut h, &[card]);
    let window = h
        .view
        .read_with(&h.cx, |v, _| v.main_window().cloned())
        .expect("main window");
    let panel = window.read_with(&h.cx, |w, _| w.cards_panel().clone());
    h.update(|window, cx| {
        panel.update(cx, |p, pcx| p.focus_card("card-wide", window, pcx));
    });
    h.settle();

    let wide = |h: &Harness| panel.read_with(&h.cx, |p, _| p.look().wide.clone());
    let open = |h: &Harness| panel.read_with(&h.cx, |p, cx| p.is_open(cx));
    h.press("w");
    h.settle();
    assert_eq!(wide(&h).as_deref(), Some("card-wide"));
    h.press("escape");
    h.settle();
    assert_eq!(wide(&h), None);
    assert!(open(&h));
    h.press("escape");
    h.settle();
    assert!(!open(&h));
    h.finish();
}

fn pictured(ws: &Workspace, id: &str) -> Card {
    let mut card = Card::new(CardKind::Info, "Retries back off", workspace_key_of(ws));
    card.id = id.to_owned();
    let folder = std::path::PathBuf::from(&card.workspace)
        .join(".kiln/cards")
        .join(id);
    std::fs::create_dir_all(&folder).expect("folder");
    for (name, colour) in [("1.png", [200, 60, 60, 255]), ("2.png", [60, 160, 60, 255])] {
        image::RgbaImage::from_pixel(600, 300, image::Rgba(colour))
            .save(folder.join(name))
            .expect("a PNG");
    }
    let mut result = ResultRecord::default();
    result.content.headline = "Retries back off".to_owned();
    result.content.pictures = vec![Picture::Pair {
        before: format!("{id}/1.png"),
        after: format!("{id}/2.png"),
        caption: "The list".to_owned(),
    }];
    card.result = Some(result);
    card
}

fn cards_panel(h: &Harness) -> Entity<CardsPanel> {
    let window = h
        .view
        .read_with(&h.cx, |v, _| v.main_window().cloned())
        .expect("main window");
    window.read_with(&h.cx, |w, _| w.cards_panel().clone())
}

fn ask(h: &mut Harness, panel: &Entity<CardsPanel>, cmd: CardCmd) {
    h.update(|window, cx| panel.update(cx, |p, pcx| p.on_card(cmd, window, pcx)));
    h.settle();
}

fn first_shot(id: &str) -> Shot {
    Shot {
        card: id.to_owned(),
        index: 0,
    }
}

fn mouse(h: &mut Harness, event: PlatformInput) {
    h.update(|window, cx| window.dispatch_event(event, cx));
    h.settle();
}

fn drag(h: &mut Harness, from: (f32, f32), to: (f32, f32)) {
    let (from, to) = (point(px(from.0), px(from.1)), point(px(to.0), px(to.1)));
    mouse(
        h,
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: from,
            click_count: 1,
            ..MouseDownEvent::default()
        }),
    );
    mouse(
        h,
        PlatformInput::MouseMove(MouseMoveEvent {
            position: to,
            pressed_button: Some(MouseButton::Left),
            ..MouseMoveEvent::default()
        }),
    );
    mouse(
        h,
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: to,
            click_count: 1,
            ..MouseUpEvent::default()
        }),
    );
}

fn enter(h: &mut Harness) {
    h.press("enter");
    release(h, "enter");
}

#[test]
fn a_picture_opens_and_escape_steps_back() {
    let mut h = Harness::new("card-viewer");
    let ws = h.open_workspace();
    let card = pictured(&ws, "card-viewer");
    raise(&mut h, &[card]);
    let panel = cards_panel(&h);
    h.update(|window, cx| {
        panel.update(cx, |p, pcx| p.focus_card("card-viewer", window, pcx));
    });
    h.settle();
    let look = |h: &Harness| panel.read_with(&h.cx, |p, _| p.look().clone());
    h.press("w");
    h.settle();
    h.update(|window, cx| window.focus_next(cx));
    h.settle();

    enter(&mut h);
    assert_eq!(look(&h).grown, Some(first_shot("card-viewer")));
    assert_eq!(look(&h).open, None);
    enter(&mut h);
    assert_eq!(look(&h).open, Some(first_shot("card-viewer")));

    drag(&mut h, (40.0, 30.0), (300.0, 30.0));
    assert_eq!(look(&h).split, 0.5);
    let width = h.update(|window, _| window.viewport_size()).width.as_f32();
    // A drag selects only when one of its ends is on text: each starts on a label.
    let labels = sweep(
        &mut h,
        &[
            (px(18.0), px(width / 2.0)),
            (px(width - 18.0), px(width / 2.0)),
        ],
        px(36.0)..px(90.0),
        COPY,
    );
    let labels: String = labels.into_iter().map(|(_, text)| text).collect();
    assert!(labels.contains("Before"), "{labels:?}");
    assert!(labels.contains("After"), "{labels:?}");
    let middle = width / 2.0;
    drag(&mut h, (middle, 368.0), (middle + 150.0, 368.0));
    assert!((look(&h).split - 0.75).abs() < 0.01, "{}", look(&h).split);

    h.press("escape");
    h.settle();
    assert_eq!(look(&h).open, None);
    assert_eq!(look(&h).grown, Some(first_shot("card-viewer")));
    assert!(look(&h).wide.is_some());
    h.press("w");
    h.settle();
    assert_eq!(look(&h).wide, None);
    h.press("escape");
    h.settle();
    assert_eq!(look(&h).grown, None);
    assert!(panel.read_with(&h.cx, |p, cx| p.is_open(cx)));
    h.press("escape");
    h.settle();
    assert!(!panel.read_with(&h.cx, |p, cx| p.is_open(cx)));
    h.finish();
}

#[test]
fn a_gone_card_hands_the_keyboard_back_to_the_panel() {
    let mut h = Harness::new("card-viewer-gone");
    let ws = h.open_workspace();
    let card = pictured(&ws, "card-gone");
    raise(&mut h, &[card]);
    let panel = cards_panel(&h);
    ask(&mut h, &panel, CardCmd::Press(first_shot("card-gone")));
    ask(&mut h, &panel, CardCmd::Press(first_shot("card-gone")));
    let look = |h: &Harness| panel.read_with(&h.cx, |p, _| p.look().clone());
    assert_eq!(look(&h).open, Some(first_shot("card-gone")));

    CardStore::new(h.dirs.cards_file())
        .append_resolved("card-gone", "", OffsetDateTime::now_utc())
        .expect("resolved");
    let terminal = area(&mut h);
    h.wait_for("the card to leave", |h| {
        terminal.read_with(&h.cx, |a, _| a.cards().iter().all(|c| !c.is_open()))
    });
    h.settle();
    assert_eq!(look(&h).open, None);
    h.press("escape");
    h.settle();
    assert!(!panel.read_with(&h.cx, |p, cx| p.is_open(cx)));
    h.finish();
}

#[test]
fn a_card_that_is_not_drawn_keeps_no_grown_picture() {
    let mut h = Harness::new("card-viewer-hidden");
    let ws = h.open_workspace();
    let cards = [pictured(&ws, "card-a"), pictured(&ws, "card-b")];
    raise(&mut h, &cards);
    let panel = cards_panel(&h);
    ask(&mut h, &panel, CardCmd::Press(first_shot("card-a")));
    let grown = |h: &Harness| panel.read_with(&h.cx, |p, _| p.look().grown.clone());
    assert_eq!(grown(&h), Some(first_shot("card-a")));
    ask(&mut h, &panel, CardCmd::Widen("card-b".to_owned()));
    assert_eq!(grown(&h), None);
    h.finish();
}

#[test]
fn folding_a_part_lets_go_of_its_picture() {
    let mut h = Harness::new("card-viewer-part");
    let ws = h.open_workspace();
    let mut card = pictured(&ws, "card-part");
    let result = card.result.as_mut().expect("a result");
    let mut part = Part {
        ticket: None,
        label: Some("first".to_owned()),
        state: PartState::Done,
        content: Default::default(),
        facts: Default::default(),
    };
    part.content.headline = "first".to_owned();
    part.content.pictures = std::mem::take(&mut result.content.pictures);
    result.parts = vec![part];
    raise(&mut h, &[card]);
    let panel = cards_panel(&h);
    let fold = CardCmd::TogglePart {
        id: "card-part".to_owned(),
        index: 0,
    };
    ask(&mut h, &panel, fold.clone());
    let in_part = Shot {
        card: "card-part".to_owned(),
        index: 256,
    };
    ask(&mut h, &panel, CardCmd::Press(in_part.clone()));
    let grown = |h: &Harness| panel.read_with(&h.cx, |p, _| p.look().grown.clone());
    assert_eq!(grown(&h), Some(in_part));
    ask(&mut h, &panel, fold);
    assert_eq!(grown(&h), None);
    h.finish();
}

#[test]
fn a_picture_inside_a_part_opens_full_screen() {
    let mut h = Harness::new("card-viewer-part-open");
    let ws = h.open_workspace();
    let mut card = pictured(&ws, "card-part");
    let result = card.result.as_mut().expect("a result");
    let mut part = Part {
        ticket: None,
        label: Some("first".to_owned()),
        state: PartState::Done,
        content: Default::default(),
        facts: Default::default(),
    };
    part.content.pictures = std::mem::take(&mut result.content.pictures);
    result.parts = vec![part];
    raise(&mut h, &[card]);
    let panel = cards_panel(&h);
    let in_part = Shot {
        card: "card-part".to_owned(),
        index: 256,
    };
    ask(&mut h, &panel, CardCmd::Press(in_part.clone()));
    ask(&mut h, &panel, CardCmd::Press(in_part.clone()));
    // The viewer closes itself when it finds no picture at the index.
    let open = panel.read_with(&h.cx, |p, _| p.look().open.clone());
    assert_eq!(open, Some(in_part));
    h.finish();
}

#[test]
fn folding_a_part_leaves_a_top_picture_grown() {
    let mut h = Harness::new("card-viewer-top");
    let ws = h.open_workspace();
    let mut card = pictured(&ws, "card-top");
    let result = card.result.as_mut().expect("a result");
    result.parts = vec![Part {
        ticket: None,
        label: Some("first".to_owned()),
        state: PartState::Done,
        content: Default::default(),
        facts: Default::default(),
    }];
    raise(&mut h, &[card]);
    let panel = cards_panel(&h);
    ask(&mut h, &panel, CardCmd::Press(first_shot("card-top")));
    let fold = CardCmd::TogglePart {
        id: "card-top".to_owned(),
        index: 0,
    };
    ask(&mut h, &panel, fold);
    let grown = panel.read_with(&h.cx, |p, _| p.look().grown.clone());
    assert_eq!(grown, Some(first_shot("card-top")));
    h.finish();
}

#[test]
fn a_part_row_unfolds_and_folds_from_the_keyboard() {
    let mut h = Harness::new("card-part-key");
    let ws = h.open_workspace();
    let mut card = Card::new(CardKind::Info, "Retries back off", workspace_key_of(&ws));
    card.id = "card-key".to_owned();
    let mut result = ResultRecord::default();
    result.content.headline = "Retries back off".to_owned();
    result.parts = vec![Part {
        ticket: None,
        label: Some("first".to_owned()),
        state: PartState::Done,
        content: Default::default(),
        facts: Default::default(),
    }];
    card.result = Some(result);
    raise(&mut h, &[card]);
    let panel = cards_panel(&h);
    h.update(|window, cx| {
        panel.update(cx, |p, pcx| p.focus_card("card-key", window, pcx));
    });
    h.settle();
    let open = |h: &Harness| panel.read_with(&h.cx, |p, cx| p.views(cx)[0].part_open);
    for _ in 0..8 {
        h.update(|window, cx| window.focus_next(cx));
        h.settle();
        enter(&mut h);
        if open(&h).is_some() {
            break;
        }
    }
    assert_eq!(open(&h), Some(0));
    enter(&mut h);
    assert_eq!(open(&h), None);
    h.finish();
}

#[test]
fn the_ticket_link_opens_the_ticket_and_leaves_the_panel_open() {
    let mut h = Harness::new("card-ticket");
    let ws = h.open_workspace();
    // Written before the sidebar starts, so its first read has it, not only its watcher.
    let ticket = create_ticket(&ws, "One", None)
        .expect("Ticket")
        .id
        .to_string();
    h.enable_tickets();
    let linked = |id: &str, to: &str| {
        let mut card = Card::new(CardKind::Info, "Retries back off", workspace_key_of(&ws));
        card.id = id.to_owned();
        card.ticket = Some(to.to_owned());
        card.result = Some(ResultRecord::default());
        card
    };
    raise(
        &mut h,
        &[
            linked("card-real", &ticket),
            linked("card-lost", "kiln-999"),
        ],
    );
    let panel = cards_panel(&h);
    let terminal = area(&mut h);
    let open = |h: &Harness| panel.read_with(&h.cx, |p, cx| p.is_open(cx));
    let follow = |h: &mut Harness, card: &str| {
        h.update(|window, cx| {
            panel.update(cx, |p, pcx| p.focus_card(card, window, pcx));
        });
        h.settle();
        h.update(|window, cx| window.focus_next(cx));
        h.settle();
        enter(h);
    };

    follow(&mut h, "card-lost");
    assert!(open(&h));
    assert_eq!(
        terminal.read_with(&h.cx, |a, _| a.detail_ticket().map(str::to_owned)),
        None
    );
    follow(&mut h, "card-real");
    assert_eq!(
        terminal.read_with(&h.cx, |a, _| a.detail_ticket().map(str::to_owned)),
        Some(ticket.clone())
    );
    assert!(open(&h));
    h.finish();
}

/// The cards panel is open and `ticket` is the one shown.
#[track_caller]
fn assert_shown_beside_the_panel(h: &mut Harness, ticket: &str) {
    let terminal = area(h);
    h.wait_for("the Ticket", |h| {
        terminal.read_with(&h.cx, |a, _| a.detail_ticket() == Some(ticket))
    });
    assert!(terminal.read_with(&h.cx, |a, _| a.cards_open()));
}

/// A Workspace with one Ticket and Tickets on.
fn one_ticket(name: &str) -> (Harness, Workspace, String) {
    let mut h = Harness::new(name);
    let ws = h.open_workspace();
    let ticket = create_ticket(&ws, "One", None)
        .expect("Ticket")
        .id
        .to_string();
    h.enable_tickets();
    (h, ws, ticket)
}

#[test]
fn a_cards_open_shows_the_ticket_and_leaves_the_panel_open() {
    let (mut h, ws, ticket) = one_ticket("card-open-ticket");
    let mut card = Card::new(CardKind::Info, "Retries back off", workspace_key_of(&ws));
    card.id = "card-open".to_owned();
    card.ticket = Some(ticket.clone());
    raise(&mut h, &[card]);
    let panel = cards_panel(&h);
    h.cx.update(|cx| {
        panel.update(cx, |p, pcx| {
            p.handle(CardCmd::Open("card-open".to_owned()), pcx);
        });
    });
    h.settle();
    assert_shown_beside_the_panel(&mut h, &ticket);
    h.finish();
}

#[test]
fn a_waiting_rows_open_ticket_leaves_the_panel_open() {
    let (mut h, ws, ticket) = one_ticket("card-row-ticket");
    let mut card = Card::new(CardKind::Decision, "Add it now?", workspace_key_of(&ws));
    card.ticket = Some(ticket.clone());
    raise(&mut h, &[card]);
    let panel = cards_panel(&h);
    // Shut and opened again on the Tickets view, so that the panel itself takes the keyboard.
    let terminal = area(&mut h);
    h.cx.update(|cx| terminal.update(cx, |a, cx| a.set_cards_open(false, cx)));
    h.settle();
    h.cx.update(|cx| panel.update(cx, |p, pcx| p.show(PanelTarget::Tickets, None, pcx)));
    h.settle();
    // The row's button is the last stop of the panel: the two tabs and Close come first.
    for _ in 0..4 {
        h.update(|window, cx| window.focus_next(cx));
        h.settle();
    }
    enter(&mut h);
    assert_shown_beside_the_panel(&mut h, &ticket);
    h.finish();
}

#[test]
fn the_status_bars_ticket_leaves_the_panel_open() {
    let (mut h, ticker) = claude_with_usage(
        "card-ticker-ticket",
        1100.0,
        Binding::Ticket("kiln-1".into()),
    );
    let ws = Workspace::open(h.root.join("ws")).expect("Workspace");
    let ticket = create_ticket(&ws, "One", None)
        .expect("Ticket")
        .id
        .to_string();
    assert_eq!(ticket, "kiln-1");
    h.enable_tickets();
    let terminal = area(&mut h);
    h.cx.update(|cx| terminal.update(cx, |a, cx| a.set_cards_open(true, cx)));
    h.wait_for("the Ticket's place on the bar", |h| {
        ticker.read_with(&h.cx, |t, _| t.painted("places").is_some())
    });
    let places = ticker
        .read_with(&h.cx, |t, _| t.painted("places"))
        .expect("painted");
    // The Ticket comes first of the places.
    click(&mut h, point(places.left() + px(8.0), places.center().y));
    assert_shown_beside_the_panel(&mut h, &ticket);
    h.finish();
}

#[test]
fn the_graph_trees_ticket_leaves_the_panel_open() {
    let (mut h, ws, ticket) = one_ticket("card-tree-ticket");
    let id = TicketId::parse(&ticket).expect("a Ticket ID");
    // The tree lists only Tickets that are linked to another.
    create_ticket(&ws, "Part", Some(&id)).expect("a child");
    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.set_ghosts_open(true, window, cx)));
    h.settle();
    let ghosts = view
        .read_with(&h.cx, |v, _| v.ghosts_panel().cloned())
        .expect("the Ghosts panel");
    h.update(|_, cx| ghosts.update(cx, |p, cx| p.set_tree(true, cx)));
    let tree = ghosts.read_with(&h.cx, |p, _| p.tree().clone());
    h.wait_for("the tree", |h| {
        tree.read_with(&h.cx, |t, cx| !t.lines(cx).is_empty())
    });
    // A click on the only row grows it and focuses it; its Ticket button is the next stop.
    let width = h.update(|window, _| window.viewport_size().width);
    // Below the panel's own controls.
    let mut y = px(228.0);
    while !tree.read_with(&h.cx, |t, _| t.is_grown(&id)) {
        assert!(y < px(400.0), "no row under the pointer");
        click(&mut h, point(width - px(150.0), y));
        y += px(12.0);
    }
    h.update(|window, cx| window.focus_next(cx));
    h.settle();
    let button = h.update(|window, cx| window.focused(cx)).expect("a button");
    let terminal = area(&mut h);
    h.cx.update(|cx| terminal.update(cx, |a, cx| a.set_cards_open(true, cx)));
    h.settle();
    h.update(|window, cx| window.focus(&button, cx));
    h.settle();
    enter(&mut h);
    assert_shown_beside_the_panel(&mut h, &ticket);
    h.finish();
}

#[test]
fn a_proposed_skill_is_saved_only_once_its_end_was_shown() {
    let mut h = Harness::new("card-proposal");
    let ws = h.open_workspace();
    let tmp = tempfile::tempdir().expect("temp folder");
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).expect("repository");
    let git = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&repo)
        .status()
        .expect("git");
    assert!(git.success());
    let steps: String = (1..=80).map(|n| format!("Step {n}.\n\n")).collect();
    let draft = format!("---\nname: many-steps\ndescription: The steps.\n---\n\n{steps}");
    std::fs::write(tmp.path().join("SKILL.md"), &draft).expect("draft");
    let user = UserConfig(tmp.path().join("user"));
    h.cx.update(|cx| cx.set_global(user));
    let session = SessionRecord {
        id: "0000aaaaaaaa00000001".into(),
        state: SessionState::Running,
        binding: Binding::Scratch,
        workspace: workspace_key_of(&ws),
        cwd: repo.to_string_lossy().into_owned(),
        agent: "claude".into(),
        branch: None,
        terminal: None,
        pid: None,
        started_at: OffsetDateTime::now_utc(),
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
    };
    let store = CardStore::new(h.dirs.cards_file());
    let why = "It saves working the steps out again.";
    let (kind, base) = (Kind::Skill, tmp.path());
    let raised = proposals::propose(&store, &session, base, kind, "SKILL.md", why, true);
    let Ok(Outcome::Raised(card)) = raised else {
        panic!("{raised:?}");
    };
    let id = card.id.clone();
    let area = area(&mut h);
    h.wait_for("the card", |h| {
        area.read_with(&h.cx, |a, _| a.cards().len() == 1)
    });
    h.cx.update(|cx| area.update(cx, |a, cx| a.set_cards_open(true, cx)));
    let window = h
        .view
        .read_with(&h.cx, |v, _| v.main_window().cloned())
        .expect("main window");
    let panel = window.read_with(&h.cx, |w, _| w.cards_panel().clone());
    h.wait_for("the draft", |h| {
        panel.read_with(&h.cx, |p, _| p.draft_state(&id).is_some())
    });
    h.update(|window, cx| {
        panel.update(cx, |p, pcx| p.focus_card(&id, window, pcx));
    });
    h.settle();

    let state = |h: &Harness| {
        panel
            .read_with(&h.cx, |p, _| p.draft_state(&id))
            .expect("draft")
    };
    let (fingerprint, seen) = state(&h);
    assert!(!seen, "the end is not on screen yet");
    let save = |h: &mut Harness| {
        let cmd = CardCmd::Save {
            id: id.clone(),
            key: proposals::SAVE_PROJECT.to_owned(),
            fingerprint,
        };
        h.cx.update(|cx| panel.update(cx, |p, cx| p.handle(cmd, cx)));
    };
    let file = repo.join(".claude/skills/many-steps/SKILL.md");
    save(&mut h);
    h.settle();
    assert!(stored(&h, &id).is_open() && !file.exists());

    for _ in 0..60 {
        h.press("pagedown");
    }
    h.wait_for("the end", |h| state(h).1);
    save(&mut h);
    save(&mut h);
    h.wait_for("the save", |h| !stored(h, &id).is_open());
    assert_eq!(std::fs::read_to_string(&file).expect("saved"), draft);
    assert!(panel.read_with(&h.cx, |p, _| p.kept(&id)), "no Undo");

    let undo = CardCmd::Undo(id.clone());
    h.cx.update(|cx| panel.update(cx, |p, cx| p.handle(undo, cx)));
    h.wait_for("the undo", |h| stored(h, &id).meta["undone"] == true);
    assert!(!file.exists());
    h.finish();
}
