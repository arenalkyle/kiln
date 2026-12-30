//! The accounts of the terminals, and holding a Claude start until there is one (ADR-0031).

use gpui::Hsla;
use kiln_core::Settings;
use kiln_core::accounts::{self, First};
use kiln_core::session::{SessionId, is_claude, split_command};
use kiln_core::settings::Account;
use kiln_core::usage::{Limits, UsageReport};

use super::*;
use crate::accounts_model::colour;
use crate::start_box::account_label;

type Run = Box<dyn FnOnce(&mut TerminalArea, &mut Context<TerminalArea>)>;

/// A start that waits for the Add account step.
pub(super) struct Held {
    /// It resumes a conversation of the first account.
    first_only: bool,
    /// The Session id already handed to the caller.
    id: Option<SessionId>,
    run: Run,
}

impl TerminalArea {
    /// Whether Claude can only start once an account is added: with none left, or to resume a
    /// conversation of the removed first one.
    pub(crate) fn account_needed(&self, resumes_first: bool) -> bool {
        self.context.as_ref().is_some_and(|(_, s)| {
            s.first_account_removed
                && (resumes_first || s.accounts.is_empty())
                && split_command(&s.agent_command)
                    .first()
                    .is_some_and(|program| is_claude(program))
        })
    }

    /// Asks for the account first when one is needed, keeping `run` for after; `id` is the
    /// Session it was promised to start. Whether it was held.
    pub(super) fn hold_for_account(
        &mut self,
        resumes_first: bool,
        id: Option<SessionId>,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) -> bool {
        if !self.account_needed(resumes_first) {
            return false;
        }
        self.drop_held_start(cx);
        self.launching.held = Some(Held {
            first_only: resumes_first,
            id,
            run: Box::new(run),
        });
        cx.emit(AreaEvent::AddAccount);
        true
    }

    /// The Add account step is over: what waited for it starts, if it can now. Whether it did.
    pub(crate) fn account_step_ended(&mut self, cx: &mut Context<Self>) -> bool {
        let needed = |a: &Self| {
            let held = a.launching.held.as_ref();
            held.is_some_and(|h| a.account_needed(h.first_only))
        };
        if needed(self) {
            if !self.account_needed(false) {
                let why = "That conversation is the main account's: add it to resume.";
                self.set_notice(why.into(), cx);
            }
            self.drop_held_start(cx);
            return false;
        }
        let Some(held) = self.launching.held.take() else {
            return false;
        };
        (held.run)(self, cx);
        true
    }

    /// Signs the first account out; it is already saved as removed. A failure takes that back,
    /// also when the Settings page is closed by then.
    pub(crate) fn sign_out_first(&mut self, program: String, first: First, cx: &mut Context<Self>) {
        self.launching.signing_out_first = true;
        let dirs = self.dirs.clone();
        let job = cx.background_spawn(async move {
            let why = accounts::sign_out_first(&program, &first).err()?;
            let back = Settings::load_from(&dirs).and_then(|mut s| {
                s.first_account_removed = false;
                s.save_to(&dirs)
            });
            Some((why.to_string(), back.map_err(|e| e.to_string())))
        });
        cx.spawn(async move |this, cx| {
            let failed = job.await;
            let _ = this.update(cx, |a, cx| a.first_signed_out(failed, cx));
        })
        .detach();
    }

    fn first_signed_out(
        &mut self,
        failed: Option<(String, Result<(), String>)>,
        cx: &mut Context<Self>,
    ) {
        self.launching.signing_out_first = false;
        cx.notify();
        let Some((why, back)) = failed else {
            return;
        };
        let mut message = format!("Could not sign out: {why}");
        match back {
            Ok(()) => {
                if let Some((_, settings)) = &mut self.context {
                    settings.first_account_removed = false;
                }
                cx.emit(AreaEvent::FirstAccountBack(message.clone()));
            }
            Err(e) => message = format!("{message}. It stays off the list: {e}"),
        }
        self.set_notice(message, cx);
    }

    pub(crate) fn signing_out_first(&self) -> bool {
        self.launching.signing_out_first
    }

    /// Whether what waits for an account was promised the Session `id`.
    pub(super) fn holds_start(&self, id: &str) -> bool {
        let held = self.launching.held.as_ref().and_then(|h| h.id.as_ref());
        held.is_some_and(|held| held.as_str() == id)
    }

    /// Forgets what waited for an account, and what was noted about it.
    pub(crate) fn drop_held_start(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.launching.held.take().and_then(|h| h.id) else {
            return;
        };
        self.launching.starting_for.retain(|(_, i)| *i != id);
        self.launching.fresh.forget(&id.to_string());
        cx.notify();
    }

    /// The colour and name of the account of a Session's terminal, once there is more than one
    /// account.
    pub(crate) fn account_mark(
        &self,
        terminal: TerminalId,
        dark: bool,
    ) -> Option<(Option<Hsla>, String)> {
        let (_, settings) = self.context.as_ref()?;
        if settings.accounts.is_empty() || !self.restore.agents.contains_key(&terminal) {
            return None;
        }
        let id = self.terminal_accounts.get(&terminal);
        let (name, edge) = account_label(
            self.account_names(),
            &settings.first_account_colour,
            &settings.accounts,
            id.map(String::as_str),
        );
        Some((edge.and_then(|c| colour(&c, dark)), name))
    }

    /// The account of the Session in `terminal`, by what it was started on here, else by its
    /// record; `None` is the first account.
    pub(crate) fn session_account(&self, terminal: TerminalId, session: &str) -> Option<String> {
        let started = self.terminal_accounts.get(&terminal).cloned();
        started.or_else(|| {
            let record = self.sessions.iter().find(|s| s.id == session)?;
            record.account.clone()
        })
    }
}

/// The limits of each account, by the name shown for it: the first account's, with no name,
/// then every further one that has a limit standing.
pub(super) fn account_limits(
    report: &UsageReport,
    names: &[kiln_core::accounts::AccountName],
    further: &[Account],
) -> Vec<(Option<String>, Limits)> {
    let mut all = vec![(None, report.limits)];
    for (id, part) in &report.accounts {
        if let Some(id) = id
            && part.limits != Limits::default()
        {
            all.push((
                Some(account_label(names, "", further, Some(id)).0),
                part.limits,
            ));
        }
    }
    all
}
