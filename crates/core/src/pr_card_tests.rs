#![allow(clippy::unwrap_used)]

use std::cell::RefCell;

use super::*;
use crate::github::{GhError, MergeMethod, NewPr, PrView};

/// A `gh` whose pull request the test sets; it records what was asked to change.
struct Fake {
    view: RefCell<PrView>,
    checks: Checks,
    /// Fails every call that changes something.
    refuse: Option<GhError>,
    /// Fails every call that reads.
    down: Option<GhError>,
    /// A head pushed while the merge was on its way.
    races: Option<&'static str>,
    /// A card store another writer puts a note in while GitHub is being read.
    meanwhile: Option<(CardStore, &'static str)>,
    calls: RefCell<Vec<String>>,
}

impl Fake {
    fn new() -> Self {
        Self {
            view: RefCell::new(PrView {
                title: "feat: widgets".into(),
                state: PrState::Open,
                base: "main".into(),
                head: "aaa".into(),
                added: 10,
                removed: 2,
                files: 3,
                unmergeable: false,
            }),
            checks: Checks {
                passed: 2,
                ..Checks::default()
            },
            refuse: None,
            down: None,
            races: None,
            meanwhile: None,
            calls: RefCell::default(),
        }
    }

    fn change(&self, call: String, state: PrState) -> GhResult<()> {
        self.calls.borrow_mut().push(call);
        if let Some(head) = self.races {
            self.view.borrow_mut().head = head.into();
            return Err(GhError::Failed("Head branch was modified.".into()));
        }
        if let Some(error) = &self.refuse {
            return Err(error.clone());
        }
        self.view.borrow_mut().state = state;
        Ok(())
    }
}

impl GitHub for Fake {
    fn view(&self, _: &PrRef) -> GhResult<PrView> {
        if let Some((store, text)) = &self.meanwhile {
            let card = stored(store);
            let mut meta = card.meta.clone();
            meta["note"] = (*text).into();
            store.append_updated(&card.id, &card.title, &meta).unwrap();
        }
        match &self.down {
            Some(error) => Err(error.clone()),
            None => Ok(self.view.borrow().clone()),
        }
    }

    fn checks(&self, _: &PrRef) -> GhResult<Checks> {
        Ok(self.checks)
    }

    fn create(&self, new: &NewPr) -> GhResult<PrRef> {
        Ok(PrRef {
            repo: new.repo.clone(),
            number: 1,
        })
    }

    fn edit_base(&self, _: &PrRef, _: &str) -> GhResult<()> {
        Ok(())
    }

    fn merge_method(&self, _: &str) -> GhResult<MergeMethod> {
        Ok(MergeMethod::Squash)
    }

    fn merge(&self, pr: &PrRef, method: MergeMethod, head: &str) -> GhResult<()> {
        let call = format!("merge {} {method:?} {head}", pr.number);
        self.change(call, PrState::Merged)
    }

    fn close(&self, pr: &PrRef) -> GhResult<()> {
        self.change(format!("close {}", pr.number), PrState::Closed)
    }
}

fn setup() -> (tempfile::TempDir, CardStore, Card) {
    let dir = tempfile::tempdir().unwrap();
    let store = CardStore::new(dir.path().join("cards.jsonl"));
    let facts = PrFacts {
        repo: "acme/widget".into(),
        number: 7,
        title: "feat: widgets".into(),
        base: "main".into(),
        head: "aaa".into(),
        added: 10,
        removed: 2,
        files: 3,
        checks: Checks {
            passed: 2,
            ..Checks::default()
        },
        before: Some("/p/before.png".into()),
        after: Some("/p/after.png".into()),
        ..PrFacts::default()
    };
    let mut card = new_card("/w", &facts);
    card.created = card.created.replace_nanosecond(0).unwrap();
    store.append_created(&card).unwrap();
    (dir, store, card)
}

fn stored(store: &CardStore) -> Card {
    store.load().unwrap().cards.remove(0)
}

fn said(card: &Card) -> Option<(&str, Option<&str>)> {
    let r = card.resolved.as_ref()?;
    Some((r.option_key.as_str(), r.text.as_deref()))
}

fn note(card: &Card) -> Option<String> {
    PrFacts::of(card).unwrap().note
}

#[test]
fn a_card_round_trips() {
    let (_d, store, card) = setup();
    assert_eq!(stored(&store), card);
    assert_eq!(card.label(), Label::Pr);
    assert!(!card.is_ticket_card());
    let facts = PrFacts::of(&card).unwrap();
    assert_eq!(facts.before.as_deref(), Some("/p/before.png"));
    assert_eq!(facts.merge_blocked(), None);
    let keys: Vec<&str> = card.options.iter().map(|o| o.key.as_str()).collect();
    assert_eq!(keys, [MERGE, DISCARD, CHAT]);
}

#[test]
fn merge_takes_the_head_shown() {
    let (_d, store, card) = setup();
    let gh = Fake::new();
    let done = answer(&store, &card, MERGE, &gh).unwrap();
    assert_eq!(said(&done), Some((MERGE, Some(MERGED))));
    assert_eq!(*gh.calls.borrow(), ["merge 7 Squash aaa"]);
    assert_eq!(said(&stored(&store)), Some((MERGE, Some(MERGED))));
}

#[test]
fn discard_closes_and_chat_resolves_nothing() {
    let (_d, store, card) = setup();
    let gh = Fake::new();
    let same = answer(&store, &card, CHAT, &gh).unwrap();
    assert!(same.is_open() && stored(&store).is_open());
    assert!(gh.calls.borrow().is_empty());
    let done = answer(&store, &card, DISCARD, &gh).unwrap();
    assert_eq!(said(&done), Some((DISCARD, Some(CLOSED))));
    assert_eq!(*gh.calls.borrow(), ["close 7"]);
}

#[test]
fn a_moved_head_is_shown_instead_of_merged() {
    let (_d, store, card) = setup();
    let gh = Fake::new();
    gh.view.borrow_mut().head = "bbb".into();
    let open = answer(&store, &card, MERGE, &gh).unwrap();
    assert!(open.is_open() && gh.calls.borrow().is_empty());
    let kept = stored(&store);
    assert_eq!(PrFacts::of(&kept).unwrap().head, "bbb");
    assert_eq!(note(&kept).as_deref(), Some(PUSHED_SINCE));

    let done = answer(&store, &kept, MERGE, &gh).unwrap();
    assert_eq!(*gh.calls.borrow(), ["merge 7 Squash bbb"]);
    assert_eq!(note(&done), None);
}

#[test]
fn a_push_during_the_merge_is_shown_too() {
    let (_d, store, card) = setup();
    let gh = Fake {
        races: Some("ccc"),
        ..Fake::new()
    };
    let open = answer(&store, &card, MERGE, &gh).unwrap();
    assert!(open.is_open());
    assert_eq!(PrFacts::of(&open).unwrap().head, "ccc");
    assert_eq!(note(&open).as_deref(), Some(PUSHED_SINCE));
}

#[test]
fn merge_waits_for_checks_and_for_github() {
    let blocked = |checks: Checks, unmergeable: bool, why: &str| {
        let (_d, store, card) = setup();
        let gh = Fake {
            checks,
            ..Fake::new()
        };
        gh.view.borrow_mut().unmergeable = unmergeable;
        let open = answer(&store, &card, MERGE, &gh).unwrap();
        assert!(open.is_open() && gh.calls.borrow().is_empty());
        assert_eq!(note(&open).as_deref(), Some(why));
    };
    let checks = |failed, pending| Checks {
        passed: 0,
        failed,
        pending,
    };
    blocked(checks(1, 1), false, "1 check failed.");
    blocked(checks(0, 2), false, "2 checks still running.");
    blocked(checks(0, 0), true, "GitHub says it cannot be merged.");
}

#[test]
fn githubs_title_and_words_lose_escapes_and_control_characters() {
    let (_d, store, card) = setup();
    let mut gh = Fake::new();
    gh.view.borrow_mut().title = "feat: \x1b[31mred\x07\u{202e}".into();
    gh.refuse = Some(GhError::Failed("\x1b]0;x\x07no\x1b[2J way\x00".into()));
    let open = answer(&store, &card, DISCARD, &gh).unwrap();
    assert_eq!(open.title, "feat: red");
    assert_eq!(note(&stored(&store)).as_deref(), Some("no way"));
}

#[test]
fn every_error_goes_on_the_card_and_leaves_it_open() {
    let words = || "octocat".to_owned();
    let errors = [
        GhError::NotInstalled,
        GhError::NotSignedIn(words()),
        GhError::NoAccess(words()),
        GhError::NotFound(words()),
        GhError::Timeout(30),
        GhError::Failed(words()),
    ];
    for error in errors {
        for option in [MERGE, DISCARD] {
            for reading in [true, false] {
                let (_d, store, card) = setup();
                let mut gh = Fake::new();
                if reading {
                    gh.down = Some(error.clone());
                } else {
                    gh.refuse = Some(error.clone());
                }
                let open = answer(&store, &card, option, &gh).unwrap();
                assert!(open.is_open() && stored(&store).is_open());
                assert_eq!(note(&stored(&store)), Some(error.to_string()));
            }
        }
    }
}

#[test]
fn a_pull_request_ended_elsewhere_resolves_the_card() {
    let ends = [
        (PrState::Merged, (MERGE, Some(MERGED))),
        (PrState::Closed, (DISCARD, Some(CLOSED))),
    ];
    for (state, expected) in ends {
        for option in [MERGE, DISCARD] {
            let (_d, store, card) = setup();
            let gh = Fake::new();
            gh.view.borrow_mut().state = state;
            let done = answer(&store, &card, option, &gh).unwrap();
            assert_eq!(said(&done), Some(expected));
            assert!(gh.calls.borrow().is_empty());
        }
        let (_d, store, card) = setup();
        let gh = Fake::new();
        gh.view.borrow_mut().state = state;
        let done = refresh(&store, &card.id, &gh).unwrap();
        assert_eq!(said(&done), Some(expected));
    }
}

#[test]
fn refresh_changes_the_card_in_place_and_keeps_it_on_an_error() {
    let (_d, store, card) = setup();
    let mut gh = Fake::new();
    refresh(&store, &card.id, &gh).unwrap();
    let lines = || {
        std::fs::read_to_string(store.path())
            .unwrap()
            .lines()
            .count()
    };
    assert_eq!(lines(), 1, "nothing changed, nothing written");

    gh.view.borrow_mut().head = "bbb".into();
    gh.view.borrow_mut().title = "feat: more widgets".into();
    gh.checks.pending = 1;
    refresh(&store, &card.id, &gh).unwrap();
    let now = stored(&store);
    assert_eq!(
        (now.id.as_str(), now.title.as_str()),
        (card.id.as_str(), "feat: more widgets")
    );
    assert_eq!(note(&now).as_deref(), Some(PUSHED_SINCE));
    assert_eq!(PrFacts::of(&now).unwrap().checks.pending, 1);

    gh.down = Some(GhError::Timeout(30));
    assert!(refresh(&store, &card.id, &gh).is_err());
    assert_eq!(stored(&store), now);
}

#[test]
fn only_the_head_the_user_saw_is_merged() {
    let (_d, store, card) = setup();
    let gh = Fake::new();
    let shown = PrFacts::of(&card).unwrap().seen();
    let seen = Seen {
        head: "000".into(),
        ..shown.clone()
    };
    let open = answer_shown(&store, &card, MERGE, &seen, &gh).unwrap();
    assert!(open.is_open() && gh.calls.borrow().is_empty());
    assert_eq!(note(&open).as_deref(), Some(PUSHED_SINCE));
}

#[test]
fn a_pull_request_moved_to_another_base_is_not_merged() {
    let (_d, store, card) = setup();
    let gh = Fake::new();
    let shown = PrFacts::of(&card).unwrap().seen();
    let seen = Seen {
        base: "develop".into(),
        ..shown
    };
    let open = answer_shown(&store, &card, MERGE, &seen, &gh).unwrap();
    assert!(open.is_open() && gh.calls.borrow().is_empty());
    assert_eq!(note(&open).as_deref(), Some(RETARGETED_SINCE));
}

#[test]
fn a_refresh_drops_a_reason_that_no_longer_holds() {
    let (_d, store, card) = setup();
    let gh = Fake {
        checks: Checks {
            pending: 1,
            ..Checks::default()
        },
        ..Fake::new()
    };
    let open = answer(&store, &card, MERGE, &gh).unwrap();
    assert_eq!(note(&open).as_deref(), Some("1 check still running."));
    let still = refresh(&store, &card.id, &gh).unwrap();
    assert_eq!(note(&still).as_deref(), Some("1 check still running."));
    let clear = refresh(&store, &card.id, &Fake::new()).unwrap();
    assert_eq!(note(&clear), None);
    assert_eq!(note(&stored(&store)), None);
}

#[test]
fn a_refresh_keeps_a_note_written_meanwhile() {
    let (_d, store, card) = setup();
    let other = CardStore::new(_d.path().join("cards.jsonl"));
    let gh = Fake {
        meanwhile: Some((other, "Refused.")),
        ..Fake::new()
    };
    gh.view.borrow_mut().added = 99;
    let kept = refresh(&store, &card.id, &gh).unwrap();
    assert_eq!(note(&kept).as_deref(), Some("Refused."));
    assert_eq!(note(&stored(&store)).as_deref(), Some("Refused."));
}
