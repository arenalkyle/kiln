//! Accepting and dismissing review finding cards (9.2).
#![allow(clippy::unwrap_used)]

mod common;

use common::Env;
use kiln_core::cards::{Card, CardKind, CardOption, CardStore};
use kiln_core::drift::resolve_card;
use kiln_core::review::deliver::{DeliveryStatus, DeliveryStore};
use kiln_core::session::{SessionId, workspace_key_of};
use serde_json::json;

fn finding(env: &Env, title: &str) -> Card {
    let mut c = Card::new(CardKind::Decision, title, workspace_key_of(&env.ws));
    c.session = Some(SessionId::parse("0000aaaaaaaa00000001").unwrap());
    c.ticket = Some("kiln-3".into());
    c.options = ["accept", "dismiss"]
        .iter()
        .map(|k| CardOption {
            key: (*k).into(),
            label: (*k).into(),
            ..Default::default()
        })
        .collect();
    c.meta = json!({"type":"review_finding","severity":"high","file":"a.rs","line":1,
        "title":title,"detail":"d","suggestion":null});
    CardStore::new(env.dirs.cards_file())
        .append_created(&c)
        .unwrap();
    c
}

#[test]
fn accept_queues_one_delivery_and_resolves_the_card() {
    let env = Env::new();
    let c = finding(&env, "Bug");
    let done = resolve_card(&env.ws, &env.dirs, &c.id, "accept").unwrap();
    assert_eq!(done.resolved.unwrap().option_key, "accept");
    // A second click (or CLI call) fails and does not queue again.
    assert!(resolve_card(&env.ws, &env.dirs, &c.id, "accept").is_err());
    assert!(resolve_card(&env.ws, &env.dirs, &c.id, "dismiss").is_err());
    let all = DeliveryStore::for_dirs(&env.dirs).load().unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].id, c.id);
    assert_eq!(all[0].status, DeliveryStatus::Pending);
    assert_eq!(all[0].session.as_deref(), Some("0000aaaaaaaa00000001"));
}

#[test]
fn dismiss_queues_nothing_and_is_recorded() {
    let env = Env::new();
    let c = finding(&env, "Bug");
    resolve_card(&env.ws, &env.dirs, &c.id[..12], "dismiss").unwrap();
    assert!(
        DeliveryStore::for_dirs(&env.dirs)
            .load()
            .unwrap()
            .is_empty()
    );
    let log = CardStore::new(env.dirs.cards_file()).load().unwrap();
    assert_eq!(
        log.cards[0].resolved.as_ref().unwrap().option_key,
        "dismiss"
    );
}

#[test]
fn a_queued_but_unresolved_card_can_be_accepted_again() {
    // The queue write succeeded, the resolution did not: the retry must not queue twice.
    let env = Env::new();
    let c = finding(&env, "Bug");
    DeliveryStore::for_dirs(&env.dirs).queue(&c).unwrap();
    resolve_card(&env.ws, &env.dirs, &c.id, "accept").unwrap();
    assert_eq!(DeliveryStore::for_dirs(&env.dirs).load().unwrap().len(), 1);
}
