//! What the user is told: new warnings and Kiln's own messages pop up at the bottom right, and
//! the warnings, errors and limits stay in the inbox until seen.

use kiln_core::inbox::{Entry, EntryKind, Inbox};
use std::collections::HashMap;

use kiln_core::patterns::HiddenWarnings;
use kiln_core::session::PreparedSession;
use kiln_core::warnings::Warning;

use super::*;
use crate::hide_form::Hide;
use crate::popups::{PopupEvent, Popups};
use crate::popups_model::{Popup, PopupKind};
use crate::warnings_model::{merged, restated};

pub(super) struct State {
    inbox: Inbox,
    popups: Entity<Popups>,
    /// Numbers the plain pop-ups, which have no inbox entry to name them.
    plain: u64,
    /// The main window shows another screen than the one that draws the pop-ups.
    main_covered: bool,
    /// The last message said.
    #[cfg(test)]
    last: Option<String>,
}

impl State {
    pub(super) fn new(dirs: &Dirs, cx: &mut Context<TerminalArea>) -> Self {
        let popups = cx.new(|_| Popups::default());
        cx.subscribe(&popups, |area, _, ev, cx| area.popup_event(ev, cx))
            .detach();
        cx.observe_self(TerminalArea::cover_popups).detach();
        Self {
            inbox: Inbox::load(dirs.inbox_file(), OffsetDateTime::now_utc()),
            popups,
            plain: 0,
            main_covered: false,
            #[cfg(test)]
            last: None,
        }
    }
}

fn popup_kind(kind: EntryKind) -> PopupKind {
    match kind {
        EntryKind::Warning => PopupKind::Warning,
        EntryKind::Error => PopupKind::Error,
        EntryKind::Limit => PopupKind::Limit,
    }
}

impl TerminalArea {
    pub fn popups(&self) -> &Entity<Popups> {
        &self.messages.popups
    }

    /// Whether the main window shows a screen without pop-ups, such as Settings.
    pub fn cover_main(&mut self, covered: bool, cx: &mut Context<Self>) {
        if covered != self.messages.main_covered {
            self.messages.main_covered = covered;
            self.cover_popups(cx);
        }
    }

    /// A window got or lost the keyboard: a pointer over its pop-ups is never heard to leave.
    pub fn window_switched(&mut self, cx: &mut Context<Self>) {
        self.messages
            .popups
            .update(cx, |p, pcx| p.hover(false, pcx));
        cx.notify();
    }

    /// The front window draws the pop-ups; with none drawing them their time stands.
    fn cover_popups(&mut self, cx: &mut Context<Self>) {
        let covered = self.messages.main_covered && self.windows.focused() == MAIN_WINDOW;
        self.messages
            .popups
            .update(cx, |p, pcx| p.cover(covered, pcx));
    }

    /// The unseen entries, oldest first.
    pub fn inbox(&self) -> &[Entry] {
        self.messages.inbox.entries()
    }

    /// The warnings of `session` not marked "Seen", newest first.
    pub fn unseen_warnings(&self, session: &str) -> Vec<&Warning> {
        self.digests.get(session).map_or_else(Vec::new, |d| {
            let unseen = d
                .warnings
                .iter()
                .filter(|w| self.messages.inbox.contains(&w.id));
            merged(unseen.collect())
        })
    }

    /// The warnings the Settings say not to show.
    pub fn hidden_warnings(&self) -> HiddenWarnings {
        self.context
            .as_ref()
            .map(|(_, s)| s.hidden_warnings.clone())
            .unwrap_or_default()
    }

    /// "Don't show this again": the Settings are the app's to write.
    pub fn hide_warnings(&mut self, choice: Hide, cx: &mut Context<Self>) {
        cx.emit(AreaEvent::HideWarnings(choice));
    }

    /// Takes the unseen warnings the Settings hide out of the inbox and off the screen.
    pub fn clear_hidden(&mut self, cx: &mut Context<Self>) {
        let ids = self.messages.inbox.hide(&self.hidden_warnings());
        if ids.is_empty() {
            return;
        }
        self.messages.popups.update(cx, |p, pcx| {
            for id in &ids {
                p.remove(id, pcx);
            }
        });
        self.save_inbox();
        cx.notify();
    }

    /// "Seen" on one pop-up or inbox row.
    pub fn mark_seen(&mut self, id: &str, cx: &mut Context<Self>) {
        let mut ids = self.messages.inbox.see(id);
        ids.push(id.to_owned());
        self.messages.popups.update(cx, |p, pcx| {
            for id in &ids {
                p.remove(id, pcx);
            }
        });
        self.save_inbox();
        cx.notify();
    }

    pub fn mark_all_seen(&mut self, cx: &mut Context<Self>) {
        self.messages.inbox.see_all();
        self.messages.popups.update(cx, Popups::clear);
        self.save_inbox();
        cx.notify();
    }

    /// Takes the warnings of the last poll into the inbox. Only those of the focused Session pop
    /// up; one raised behind it does not do so later.
    pub(super) fn take_in_warnings(&mut self, cx: &mut Context<Self>) {
        self.clear_hidden(cx);
        let hidden = self.hidden_warnings();
        let mut changed = false;
        // A hidden one counts as seen: showing its kind again is for new ones only.
        for w in self.digests.values().flat_map(|d| &d.warnings) {
            if hidden.hides(&w.words) {
                let at = w.ts.unix_timestamp();
                changed |= self.messages.inbox.silence(&w.id, at);
            }
        }
        let focused = self
            .active_terminal(self.windows.focused())
            .and_then(|t| self.session_in(t))
            .map(|s| s.id.clone());
        let mut found: Vec<Entry> = self
            .digests
            .iter()
            .flat_map(|(session, digest)| {
                merged(digest.warnings.iter().collect())
                    .into_iter()
                    .filter(|w| !hidden.hides(&w.words))
                    .map(move |w| (session, w))
            })
            .map(|(session, w)| Entry {
                id: w.id.clone(),
                kind: EntryKind::Warning,
                text: w.text(|id| self.session_name(id)),
                session: Some(session.clone()),
                base: restated(w).map(str::to_owned),
                words: w.words.clone(),
                at: w.ts.unix_timestamp(),
            })
            .collect();
        // A destructive command in a shared checkout is in both Sessions' digests under one ID.
        // The entry is that of the Session that ran it, which has the `base`; the focused
        // Session's pop-up says it in its own words.
        let own: HashMap<String, String> = found
            .iter()
            .filter(|e| e.session == focused)
            .map(|e| (e.id.clone(), e.text.clone()))
            .collect();
        found.sort_by(|a, b| (a.at, &a.id, a.base.is_none()).cmp(&(b.at, &b.id, b.base.is_none())));
        found.dedup_by(|later, first| later.id == first.id);
        for entry in found {
            if !self.messages.inbox.add_warning(entry.clone()) {
                changed |= self.messages.inbox.reword(&entry.id, &entry.text);
                // A same-file warning keeps its ID while its time moves with each edit.
                for id in std::iter::once(&entry.id).chain(&entry.base) {
                    changed |= self.messages.inbox.met(id, entry.at);
                }
                continue;
            }
            changed = true;
            let pops = own.get(&entry.id).cloned();
            self.messages.popups.update(cx, |p, pcx| {
                if let Some(base) = &entry.base {
                    p.remove(base, pcx);
                }
                if let Some(text) = pops {
                    let popup = Popup {
                        key: entry.id,
                        kind: PopupKind::Warning,
                        text,
                        words: Some(entry.words),
                    };
                    p.push(popup, pcx);
                }
            });
        }
        if changed {
            self.save_inbox();
            cx.notify();
        }
    }

    /// Pops up a plain result, which the inbox does not keep.
    pub fn set_notice(&mut self, message: String, cx: &mut Context<Self>) {
        self.messages.plain += 1;
        let key = format!("plain:{}", self.messages.plain);
        self.pop_up(key, PopupKind::Plain, message, cx);
    }

    /// Pops up an error or a refusal, which stays in the inbox until seen.
    pub fn set_error(&mut self, message: String, cx: &mut Context<Self>) {
        let id = self.keep(EntryKind::Error, &message, cx);
        self.pop_up(id, popup_kind(EntryKind::Error), message, cx);
    }

    /// Puts a usage limit in the inbox; `popup` also shows it, where no desktop notification
    /// did.
    pub(crate) fn set_limit(&mut self, message: String, popup: bool, cx: &mut Context<Self>) {
        let id = self.keep(EntryKind::Limit, &message, cx);
        if popup {
            self.pop_up(id, popup_kind(EntryKind::Limit), message, cx);
        }
    }

    /// Reads the inbox again, as a start of the app does.
    #[cfg(test)]
    pub fn restart_inbox(&mut self, cx: &mut Context<Self>) {
        self.messages.popups.update(cx, Popups::clear);
        let now = OffsetDateTime::now_utc();
        self.messages.inbox = Inbox::load(self.dirs.inbox_file(), now);
        self.take_in_warnings(cx);
    }

    /// The last message said.
    #[cfg(test)]
    pub fn notice(&self) -> Option<&str> {
        self.messages.last.as_deref()
    }

    fn keep(&mut self, kind: EntryKind, message: &str, cx: &mut Context<Self>) -> String {
        let now = OffsetDateTime::now_utc();
        let id = self.messages.inbox.add_message(kind, message, now);
        self.save_inbox();
        cx.notify();
        id
    }

    fn pop_up(&mut self, key: String, kind: PopupKind, text: String, cx: &mut Context<Self>) {
        #[cfg(test)]
        {
            self.messages.last = Some(text.clone());
        }
        let popup = Popup {
            key,
            kind,
            text,
            words: None,
        };
        self.messages.popups.update(cx, |p, pcx| p.push(popup, pcx));
        cx.notify();
    }

    /// What a Session's start had to say. A window in place of the headless browser is the one
    /// thing among it that did not fail.
    pub(super) fn say_start(&mut self, p: &PreparedSession, said: String, cx: &mut Context<Self>) {
        if p.notices.is_empty() && p.browser_error.is_none() && p.kit_problem.is_none() {
            self.set_notice(said, cx);
        } else {
            self.set_error(said, cx);
        }
    }

    fn popup_event(&mut self, ev: &PopupEvent, cx: &mut Context<Self>) {
        match ev {
            PopupEvent::Seen(id) => {
                self.mark_seen(id, cx);
                // The last button is gone: typing goes to the terminal.
                if self.messages.popups.read(cx).is_empty() {
                    self.type_in_terminal(cx);
                }
            }
            PopupEvent::Hide(choice) => {
                self.hide_warnings(choice.clone(), cx);
                self.type_in_terminal(cx);
            }
            PopupEvent::MenuClosed => self.type_in_terminal(cx),
            PopupEvent::More => cx.emit(AreaEvent::ShowInbox),
        }
    }

    fn type_in_terminal(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = self.active_terminal(self.windows.focused()) {
            self.activate(t, cx);
        }
    }

    fn save_inbox(&self) {
        if let Err(e) = self.messages.inbox.save() {
            eprintln!("kiln: cannot save the inbox: {e}");
        }
    }
}

/// The notice after an answer or an accepted finding, in the words of the card's delivery line.
pub(super) fn resolved_notice(
    said: &str,
    delivery: Option<&crate::cards_model::DeliveryView>,
) -> String {
    match delivery {
        Some(d) => format!("{said}. {}.", d.label),
        None => format!("{said}."),
    }
}

/// The notice after a paste: what went to the agents.
pub(super) fn sent_notice(answers: usize, findings: usize) -> String {
    let count = |n: usize, what: &str| match n {
        0 => None,
        1 => Some(format!("1 {what}")),
        n => Some(format!("{n} {what}s")),
    };
    let parts: Vec<String> = [
        count(answers, "answer"),
        count(findings, "accepted finding"),
    ]
    .into_iter()
    .flatten()
    .collect();
    format!("Sent {} to the agent.", parts.join(" and "))
}
