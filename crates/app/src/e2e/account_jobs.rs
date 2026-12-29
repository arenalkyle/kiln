//! What goes on beside the Accounts page: a sign-out of the first account that outlasts it, and
//! a Ghost that waits for that account.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::Entity;
use kiln_core::ghost::director::{Director, Runner, request_stop, take_back_stop};
use kiln_core::ghost::run::{Outcome, Prompt, Step, StepResult};
use kiln_core::session::{Binding, SessionId};
use kiln_core::settings::Repo;
use kiln_core::ticket::{AGENT_READY_LABEL, Ticket, allow_agent_ready, create_ticket};
use kiln_core::windows::MAIN_WINDOW;
use kiln_core::{Dirs, Settings, Workspace};

use super::account_removal::{
    area, bring_back, forget, page, remove, sign_in_first, sign_outs, terminals,
};
use super::accounts::{SignIn, accounts, saved};
use super::{Harness, ScreenKind};
use crate::settings_view::{SettingsEvent, SettingsView};

/// Removes the first account and closes Settings before `claude auth logout` has run: the harness
/// runs it at the next `settle`, so nothing here settles.
fn closed_mid_sign_out(name: &str, fails: bool) -> Harness {
    super::sessions::hook_beside_this_test();
    let (mut h, page) = accounts(name, SignIn::Succeeds);
    sign_in_first(&h);
    if fails {
        fs::write(h.root.join("bin").join("fail-logout"), "").expect("flag");
    }
    remove(&mut h, &page, None);
    close(&mut h, &page);
    drop(page);

    // Until it ends nothing starts on the account, and it cannot be taken back.
    let before = terminals(&h);
    ask_start(&mut h);
    assert_eq!(h.screen(), ScreenKind::Settings, "asked for an account");
    let asked = self::page(&h);
    bring_back(&mut h, &asked);
    assert!(h.cx.update(|cx| asked.read(cx).account_message().is_some()));
    assert!(saved(&h).first_account_removed);
    assert_eq!(terminals(&h), before);
    close(&mut h, &asked);
    assert_eq!(sign_outs(&h), 0, "still to run");
    h
}

/// [`super::account_removal::start`] without the `settle`, which would run the sign-out.
fn ask_start(h: &mut Harness) {
    let area = area(h);
    h.update(|_, cx| {
        area.update(cx, |a, cx| {
            a.start_session(MAIN_WINDOW, Binding::Scratch, cx)
                .expect("asked for");
        });
    });
}

fn close(h: &mut Harness, page: &Entity<SettingsView>) {
    h.update(|_, cx| page.update(cx, |_, cx| cx.emit(SettingsEvent::Cancelled)));
    assert_eq!(h.screen(), ScreenKind::Main);
}

#[test]
fn a_sign_out_ends_with_settings_closed() {
    let mut h = closed_mid_sign_out("jobs-signed-out", false);
    h.wait_for("the sign-out", |h| {
        sign_outs(h) == 1 && !area(h).read_with(&h.cx, |a, _| a.signing_out_first())
    });
    assert!(saved(&h).first_account_removed);
    h.finish();
}

#[test]
fn a_sign_out_that_fails_with_settings_closed_is_said_and_taken_back() {
    let mut h = closed_mid_sign_out("jobs-sign-out-fails", true);
    h.wait_for("the failure", |h| {
        area(h).read_with(&h.cx, |a, _| {
            a.notice().is_some_and(|n| n.contains("Could not sign out"))
        })
    });
    assert!(!saved(&h).first_account_removed);
    assert!(!area(&h).read_with(&h.cx, |a, _| a.account_needed(true)));
    h.finish();
}

/// The account and whether it resumed, of each step.
#[derive(Default)]
struct Steps(Mutex<Vec<(Option<String>, bool)>>);

impl Runner for Steps {
    fn step(&self, _: &Settings, step: &Step, stop: &AtomicBool) -> kiln_core::Result<StepResult> {
        let (conversation, resumed) = match &step.prompt {
            Prompt::Named { conversation, .. } => (conversation.clone(), false),
            Prompt::Resume { conversation, .. } => (conversation.clone(), true),
            Prompt::Task(_) => (String::new(), false),
        };
        self.0.lock().unwrap().push((step.account.clone(), resumed));
        while !stop.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(StepResult {
            session: step.id.clone().unwrap_or_else(SessionId::generate),
            conversation,
            ran: true,
            outcome: Outcome::Stopped,
            first_request_tokens: None,
            output_tokens: None,
        })
    }

    fn checks(&self, _: &Path, _: &[String], _: &AtomicBool) -> kiln_core::Result<Option<String>> {
        Ok(None)
    }
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.test"])
        .args(args)
        .current_dir(dir)
        .status()
        .expect("git")
        .success();
    assert!(ok, "git {args:?}");
}

/// A Ghost is paused on the first account, which `take_away` then removes; it goes on once the
/// account is back.
fn a_paused_ghost_waits(name: &str, take_away: impl FnOnce(&mut Harness, &Entity<SettingsView>)) {
    let (mut h, page) = accounts(name, SignIn::Succeeds);
    sign_in_first(&h);
    // Absolute, as the app's are: git reads a worktree's path from inside the repository.
    let base = std::path::absolute(&h.root).expect("absolute root");
    let dirs = Dirs::new(base.join("config"), base.join("data"));
    let ws = Workspace::open(base.join("ws")).expect("Workspace");
    let repo = tempfile::tempdir().expect("temp dir");
    git(repo.path(), &["init", "-q"]);
    git(repo.path(), &["commit", "-qm", "start", "--allow-empty"]);
    let mut settings = saved(&h);
    settings.repos = vec![Repo {
        name: "app".into(),
        path: repo.path().to_owned(),
        ..Repo::default()
    }];
    settings.save_to(&dirs).expect("settings");
    let id = create_ticket(&ws, "One", None).expect("Ticket").id;
    let path = ws.tickets_dir().join(format!("{id}.md"));
    let mut ticket = Ticket::read(&path).expect("Ticket");
    ticket.repo = Some("app".into());
    ticket.labels = vec![AGENT_READY_LABEL.into()];
    ticket.save(&path).expect("Ticket");
    allow_agent_ready(&dirs, &ws, &ticket).expect("allowed");
    let id = id.to_string();

    settings.ghosts.on = true;
    let steps = Arc::new(Steps::default());
    let mut director = Director::new(ws.clone(), dirs.clone(), steps.clone()).expect("director");
    director.tick(&settings).expect("a tick");
    h.wait_for("the step", |_| !steps.0.lock().unwrap().is_empty());
    request_stop(&dirs, None, &id).expect("stopped");
    h.wait_for("the Ghost's stop", |_| {
        director.tick(&settings).expect("a tick");
        !director.busy()
    });

    take_away(&mut h, &page);
    let mut settings = saved(&h);
    settings.ghosts.on = true;
    assert!(settings.first_account_removed);
    take_back_stop(&ws, &dirs, &settings, Some(&id)).expect("goes on");
    director.restart(Some(&id)).expect("restarted");
    director.tick(&settings).expect("a tick");
    let card = director.state().runs[&id].cards.first().cloned();
    let card = card.expect("a card that asks for the account");
    assert_eq!(steps.0.lock().unwrap().len(), 1, "nothing ran");

    bring_back(&mut h, &page);
    h.wait_for("the account back", |h| !saved(h).first_account_removed);
    let mut settings = saved(&h);
    settings.ghosts.on = true;
    kiln_core::cards::CardStore::new(dirs.cards_file())
        .append_resolved(&card, "yes", kiln_core::time::OffsetDateTime::now_utc())
        .expect("answered");
    h.wait_for("the Ghost going on", |_| {
        director.tick(&settings).expect("a tick");
        steps.0.lock().unwrap().len() == 2
    });
    assert_eq!(steps.0.lock().unwrap()[1], (None, true));
    request_stop(&dirs, None, &id).expect("stopped");
    h.wait_for("the Ghost's stop", |_| {
        director.tick(&settings).expect("a tick");
        !director.busy()
    });
    drop(director);
    h.finish();
}

#[test]
fn a_paused_ghost_waits_for_the_account_taken_off_the_list() {
    a_paused_ghost_waits("jobs-ghost-forget", forget);
}

#[test]
fn a_paused_ghost_waits_for_the_signed_out_account() {
    a_paused_ghost_waits("jobs-ghost-sign-out", |h, page| {
        remove(h, page, None);
        h.wait_for("the sign-out", |h| {
            sign_outs(h) == 1 && !area(h).read_with(&h.cx, |a, _| a.signing_out_first())
        });
    });
}
