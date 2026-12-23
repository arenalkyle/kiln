//! Answering a Decision card with the keyboard (ADR-0014), through the real panel: what is sent,
//! what is queued for the agent, and what a card put aside does to the count.

use kiln_core::Workspace;
use kiln_core::cards::{Card, CardKind, CardOption, CardStore, DECISION_META};
use kiln_core::review::deliver::DeliveryStore;
use kiln_core::session::{SessionId, workspace_key_of};
use kiln_core::time::OffsetDateTime;
use serde_json::json;

use super::Harness;
use super::sessions::area;
use crate::cards_model::open_counts;

/// An agent's question with two options, raised `minutes` ago.
pub(super) fn agent_card(ws: &Workspace, id: &str, question: &str, minutes: i64) -> Card {
    let mut card = Card::new(CardKind::Decision, question, workspace_key_of(ws));
    card.id = id.to_owned();
    // Half a minute past, so that the age shown holds while the test runs.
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

fn raise(h: &mut Harness, cards: &[Card]) {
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

fn stored(h: &Harness, id: &str) -> Card {
    let log = CardStore::new(h.dirs.cards_file()).load().expect("cards");
    log.find(id).expect("card").clone()
}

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

    // The first card has the focus. Nothing is chosen, so Enter sends nothing.
    h.press("enter");
    assert!(stored(&h, "card-first").is_open());

    // Tab goes over the two rows to the text box, where card keys are just text and Esc
    // comes back.
    for _ in 0..3 {
        h.press("tab");
    }
    h.type_text("1l");
    h.press("escape");
    assert!(stored(&h, "card-first").is_open() && !stored(&h, "card-first").put_aside);
    assert_eq!(counts(&h), (2, 0));

    // Closing the panel keeps what was typed.
    h.cx.update(|cx| area.update(cx, |a, cx| a.set_cards_open(false, cx)));
    h.settle();
    h.cx.update(|cx| area.update(cx, |a, cx| a.set_cards_open(true, cx)));
    h.settle();

    // 2 chooses, Enter sends the choice with the typed note.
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
    // The notice says what the card says: here there is no Session to send to.
    let (notice, label) = area.read_with(&h.cx, |a, _| {
        let view = a.delivery_view("card-first").expect("delivery");
        (a.notice().map(str::to_owned), view.label)
    });
    assert_eq!(label, "Not sent yet: no Session to send it to");
    assert_eq!(notice, Some(format!("Answered. {label}.")));
    assert_eq!(counts(&h), (1, 0));

    // The answered card stays; the next one is reached by closing and opening again.
    h.cx.update(|cx| area.update(cx, |a, cx| a.set_cards_open(false, cx)));
    h.settle();
    h.cx.update(|cx| area.update(cx, |a, cx| a.set_cards_open(true, cx)));
    h.settle();
    h.press("l");
    h.wait_for("the card to be put aside", |h| {
        stored(h, "card-second").put_aside
    });
    h.wait_for("the count", |h| counts(h) == (0, 0));

    // Ctrl+Enter in the box with nothing chosen is the user's own answer.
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
