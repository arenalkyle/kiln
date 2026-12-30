//! Opening, answering and putting aside cards, and delivering the answers.

use kiln_core::cards::ANSWERED_FROM;
use kiln_core::github::{GhCli, GitHub};
use kiln_core::pr_card::{self, Seen};
use kiln_core::todo::{self, Op};
use kiln_core::usage::Limits;

use super::account::account_limits;
use super::*;

/// What pull request cards reach outside Kiln with, and the Sessions Chat has resumed.
#[derive(Default)]
pub struct PrLinks {
    /// GitHub; `None` is the `gh` command. Tests set a fake.
    pub github: Option<Arc<dyn GitHub + Send + Sync>>,
    /// The terminal of each conversation Chat has resumed, by conversation id, `None` while it
    /// starts.
    resumed: HashMap<String, Option<TerminalId>>,
}

impl gpui::Global for PrLinks {}

/// What is left to do about an ended conversation.
#[derive(Debug, PartialEq, Eq)]
enum Claim {
    /// Another Chat is resuming it.
    Starting,
    /// It was resumed, and that terminal is still in a pane.
    Shown(TerminalId),
    /// The caller resumes it, and is the only one to.
    Start,
}

impl PrLinks {
    /// Checks and marks in one step, so two cards of one conversation start one agent.
    fn claim(&mut self, conversation: &str, open: impl Fn(TerminalId) -> bool) -> Claim {
        match self.resumed.get(conversation) {
            Some(None) => Claim::Starting,
            Some(Some(terminal)) if open(*terminal) => Claim::Shown(*terminal),
            _ => {
                self.resumed.insert(conversation.to_owned(), None);
                Claim::Start
            }
        }
    }
}

fn github(cx: &App) -> Arc<dyn GitHub + Send + Sync> {
    cx.try_global::<PrLinks>()
        .and_then(|l| l.github.clone())
        .unwrap_or_else(|| {
            let gh = GhCli::default();
            // Tests never run the real `gh`: without a fake, it is not installed.
            #[cfg(test)]
            let gh = GhCli {
                command: Vec::new(),
                ..gh
            };
            Arc::new(gh)
        })
}

/// Merge or Discard on the pull request card `id`, by a user who saw `seen`. Blocks on `gh`.
fn answer_pr(
    store: &CardStore,
    id: &str,
    option: &str,
    seen: &Seen,
    gh: &dyn GitHub,
) -> kiln_core::Result<Card> {
    let card = store.load()?.find(id)?.clone();
    if !pr_card::is_pr(&card) {
        return Err(kiln_core::Error::Card(format!(
            "card {id} is no pull request card"
        )));
    }
    if !card.is_open() {
        return Ok(card);
    }
    // The user answered in the app, so this is not by an agent.
    pr_card::answer_shown(store, &card, option, seen, gh)
}

/// What the phone's pages need from the running app; the rest they read from disk.
pub struct PhoneView {
    pub ws: Workspace,
    pub dirs: Dirs,
    /// [`workspace_key_of`] `ws`.
    pub workspace: String,
    pub tickets: bool,
    /// Sessions that wait on a permission or a question, longest wait first.
    pub waiting: Vec<NeedsRow>,
    /// [`account_limits`] of the last poll.
    pub limits: Vec<(Option<String>, Limits)>,
}

/// Told what a write asked for by [`TerminalArea`] came to.
pub(crate) type Done<T> = Box<dyn FnOnce(Result<T, String>)>;

/// `card`, or why a phone's answer to it came too late.
fn still_open(store: &CardStore, id: &str) -> Result<(), String> {
    let log = store.load().map_err(|e| e.to_string())?;
    let card = log.find(id).map_err(|e| e.to_string())?;
    if card.is_open() {
        Ok(())
    } else {
        Err(format!("card {id} is already resolved"))
    }
}

/// Marks the resolved card as answered from the phone `from`, on disk and in `done`.
fn mark_answered(store: &CardStore, done: &mut Card, from: &str) {
    // The answer counts whether or not the mark can be written.
    let _ = store.append_answered_from(&done.id, from);
    kiln_core::cards::set_answered_from(done, from);
}

/// `error`, or who answered first when that was a phone.
fn answered_elsewhere(store: &CardStore, id: &str, error: String) -> String {
    let log = store.load().ok();
    let card = log.as_ref().and_then(|l| l.find(id).ok());
    match card.and_then(|c| c.meta[ANSWERED_FROM].as_str()) {
        Some(phone) => format!("it was already answered from {phone}"),
        None => error,
    }
}

/// Resolved cards kept for the panel's "show resolved" list.
pub(super) const RESOLVED_KEPT: usize = 100;

/// The notice after an answer or an accepted finding, in the words of the card's delivery line.
fn resolved_notice(said: &str, delivery: Option<&crate::cards_model::DeliveryView>) -> String {
    match delivery {
        Some(d) => format!("{said}. {}.", d.label),
        None => format!("{said}."),
    }
}

/// The notice after a paste: what went to the agents.
fn sent_notice(answers: usize, findings: usize) -> String {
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

#[derive(Default)]
pub(super) struct State {
    /// Card resolutions (results attached included), off the UI thread and in order.
    pub(super) card_writes: Writes,
    /// Pull request cards with a Merge or Discard on its way to GitHub.
    pub(super) pr_sends: HashSet<String>,
    pub(super) delivery_verdicts: HashMap<String, Verdict>,
    pub(super) delivery_pump: deliver::Pump,
    pub(super) asked_session: Option<String>,
}

impl TerminalArea {
    /// Sends accepted findings whose Session is ready for them (see [`deliver`]). `force` is a
    /// delivery the user asked to send now. True when something changed on screen.
    pub(super) fn pump_deliveries(&mut self, force: Option<&str>) -> bool {
        self.pump_deliveries_at(force, OffsetDateTime::now_utc())
    }

    /// `--smoke` only: one whole poll now, then a delivery pass with the clock `ahead` of real
    /// time, so every timed delivery wait has run out without sleeping through it. False when the
    /// poll could not run (the index was busy).
    pub fn smoke_poll_ahead(
        &mut self,
        ahead: kiln_core::time::Duration,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(result) = self.poll_job().and_then(PollJob::run) else {
            return false;
        };
        self.apply_poll(Some(result), cx);
        if self.pump_deliveries_at(None, OffsetDateTime::now_utc() + ahead) {
            cx.notify();
        }
        true
    }

    /// [`Self::pump_deliveries`] with the time the delivery waits are measured against.
    fn pump_deliveries_at(&mut self, force: Option<&str>, now: OffsetDateTime) -> bool {
        if !self.deliveries.iter().any(Delivery::is_pending)
            && self.card_state.delivery_verdicts.is_empty()
        {
            return false;
        }
        let mut pump = std::mem::take(&mut self.card_state.delivery_pump);
        let report = pump.run(
            &deliver::Env {
                dirs: &self.dirs,
                sessions: &self.sessions,
                attention: &self.attention,
                own_pid: std::process::id(),
                now,
            },
            &self.service,
            force,
        );
        self.card_state.delivery_pump = pump;
        match report {
            Ok(r) => {
                if !r.sent.is_empty() {
                    let ids: Vec<&String> = r.sent.iter().flat_map(|s| &s.ids).collect();
                    let answers = self
                        .deliveries
                        .iter()
                        .filter(|d| d.answer && ids.contains(&&d.id))
                        .count();
                    self.notice = Some(sent_notice(answers, ids.len() - answers));
                    self.deliveries = DeliveryStore::for_dirs(&self.dirs)
                        .load()
                        .unwrap_or_default();
                }
                let changed = !r.sent.is_empty() || r.pending != self.card_state.delivery_verdicts;
                self.card_state.delivery_verdicts = r.pending;
                changed
            }
            Err(e) => {
                self.notice = Some(format!("Could not send to the agent: {e}"));
                true
            }
        }
    }

    /// Types `text` into the focused terminal of `window` without submitting it, when that
    /// terminal is a Claude Session's agent and the text cannot answer a prompt (see
    /// [`deliver::decide`]). Returns the terminal, or why nothing was typed.
    ///
    /// At `force: true`: Nothing is submitted, so a busy agent or a draft is no reason to hold
    /// back.
    ///
    /// At `terminal.paste(&deliver::clean(text, …`: A paste by the user: it counts as their draft,
    /// so no finding is sent on top of it.
    pub fn type_into_claude(
        &mut self,
        window: WindowId,
        text: &str,
    ) -> Result<TerminalId, &'static str> {
        let id = self
            .active_terminal(window)
            .ok_or("no terminal is focused")?;
        let own_pid = std::process::id();
        let session = self
            .sessions
            .iter()
            .filter(|s| s.terminal == Some(id.0) && s.pid.is_none_or(|p| p == own_pid))
            .filter(|s| s.state != SessionState::Ended)
            .max_by_key(|s| s.started_at)
            .ok_or("the focused terminal is not a Claude Session")?;
        let verdict = deliver::decide(&deliver::Facts {
            session: Some(session),
            attention: self.attention.get(&session.id),
            term: deliver::Terminals::facts(&self.service, id.0, &session.id),
            inputs: &[],
            own_pid,
            now: OffsetDateTime::now_utc(),
            last_sent: None,
            force: true,
        });
        if verdict != Verdict::Send {
            return Err(verdict.label());
        }
        let terminal = self.service.get(id).ok_or("the terminal is closed")?;
        terminal.paste(&deliver::clean(text, deliver::FINDING_CHARS).replace('\n', " "));
        Ok(id)
    }

    /// What the card of an accepted finding shows about its delivery.
    pub fn delivery_view(&self, card: &str) -> Option<crate::cards_model::DeliveryView> {
        let d = self.deliveries.iter().find(|d| d.id == card)?;
        Some(crate::cards_model::delivery_view(
            d,
            self.card_state.delivery_verdicts.get(card).copied(),
        ))
    }

    /// "Send now": tries the delivery at once, skipping the wait for an idle agent (never a
    /// permission prompt, a question, a shell or an ended Session).
    pub fn send_delivery_now(&mut self, card: &str, cx: &mut Context<Self>) {
        self.pump_deliveries(Some(card));
        let still = self.card_state.delivery_verdicts.get(card).copied();
        if let Some(v) = still
            && !self
                .deliveries
                .iter()
                .any(|d| d.id == card && !d.is_pending())
        {
            self.notice = Some(format!("Not sent: {}.", v.label()));
        }
        cx.notify();
    }

    /// Gives up on a pending delivery.
    pub fn cancel_delivery(&mut self, card: &str, cx: &mut Context<Self>) {
        match DeliveryStore::for_dirs(&self.dirs).cancel(card) {
            Ok(_) => {
                self.deliveries = DeliveryStore::for_dirs(&self.dirs)
                    .load()
                    .unwrap_or_default();
                self.card_state.delivery_verdicts.remove(card);
            }
            Err(e) => self.notice = Some(format!("Could not cancel the delivery: {e}")),
        }
        cx.notify();
    }

    pub fn cards_open(&self) -> bool {
        self.cards_open
    }

    /// The window whose card panel is open.
    pub fn cards_window(&self) -> WindowId {
        self.cards_window
    }

    /// Opens the card panel of `window`, closing any other window's.
    pub fn open_cards_in(&mut self, window: WindowId, cx: &mut Context<Self>) {
        if !self.cards_open || self.cards_window != window {
            self.cards_open = true;
            self.cards_window = window;
            cx.notify();
        }
    }

    /// Opens (in the main window) or closes the card panel.
    pub fn set_cards_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if open {
            self.open_cards_in(MAIN_WINDOW, cx);
        } else if self.cards_open {
            self.cards_open = false;
            self.card_state.asked_session = None;
            cx.notify();
        }
    }

    /// The Ticket open in the sidebar's detail view.
    pub fn detail_ticket(&self) -> Option<&str> {
        self.detail_ticket.as_deref()
    }

    pub fn set_detail_ticket(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.detail_ticket != id {
            self.detail_ticket = id;
            cx.notify();
        }
    }

    /// What a phone's pages show from here; `None` before a Workspace is open.
    pub fn phone_view(&self) -> Option<PhoneView> {
        let (ws, settings) = self.context.as_ref()?;
        Some(PhoneView {
            ws: ws.clone(),
            dirs: self.dirs.clone(),
            workspace: self.workspace_key.clone(),
            tickets: self.tickets_enabled(),
            waiting: crate::ticker_model::without_decisions(self.needs_you()),
            limits: account_limits(&self.usage, self.account_names(), &settings.accounts),
        })
    }

    /// Adds or ticks a todo, in line with the other writes. `done` is not called when the same
    /// write is already waiting.
    pub(crate) fn change_todo(&mut self, op: Op, done: Done<()>, cx: &mut Context<Self>) {
        let Some((ws, _)) = self.context.clone() else {
            return done(Err("no Workspace is open".into()));
        };
        let Some(turn) = self
            .card_state
            .card_writes
            .begin("todo.md", &format!("{op:?}"))
        else {
            return;
        };
        let write = turn.id;
        let job = cx.background_spawn(
            turn.run(move || todo::change(&ws, &op).map(drop).map_err(|e| e.to_string())),
        );
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |a, _| a.card_state.card_writes.finish(write));
            done(result);
        })
        .detach();
    }

    /// Puts the open card `id` aside, or brings it back. Not an answer: it stays open.
    pub fn put_card_aside(&mut self, id: &str, on: bool, cx: &mut Context<Self>) {
        self.put_card_aside_telling(id, on, Box::new(|_| ()), cx);
    }

    /// [`Self::put_card_aside`], telling `done` how it went.
    pub(crate) fn put_card_aside_telling(
        &mut self,
        id: &str,
        on: bool,
        told: Done<()>,
        cx: &mut Context<Self>,
    ) {
        let op = if on { "put aside" } else { "bring back" };
        let Some(turn) = self.card_state.card_writes.begin(id, op) else {
            return;
        };
        let write = turn.id;
        let (dirs, card) = (self.dirs.clone(), id.to_owned());
        let job = cx.background_spawn(turn.run(move || {
            CardStore::new(dirs.cards_file())
                .put_aside(&card, on)
                .map_err(|e| e.to_string())
        }));
        cx.spawn(async move |this, cx| {
            let result = job.await;
            told(result.as_ref().map(drop).map_err(String::clone));
            let _ = this.update(cx, |a, cx| {
                a.card_state.card_writes.finish(write);
                match result {
                    Ok(done) => {
                        a.card_writes_done += 1;
                        if let Some(c) = a.cards.iter_mut().find(|c| c.id == done.id) {
                            c.put_aside = done.put_aside;
                        }
                    }
                    Err(e) => a.notice = Some(format!("Could not put the card aside: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Carries out `option` of the open card `id` (off the UI thread: `attach` writes the
    /// Working Doc) and marks it resolved in the list. The receiver gets whether it resolved.
    pub fn resolve_card_option(
        &mut self,
        id: &str,
        option: &str,
        cx: &mut Context<Self>,
    ) -> flume::Receiver<bool> {
        self.answer_card_option(id, option, None, cx)
    }

    /// [`Self::resolve_card_option`] with the user's note, or their own answer.
    ///
    /// At `a.pump_deliveries(None);`: One pass first, so the notice says what the card says.
    pub fn answer_card_option(
        &mut self,
        id: &str,
        option: &str,
        text: Option<String>,
        cx: &mut Context<Self>,
    ) -> flume::Receiver<bool> {
        if self.cards.iter().any(|c| c.id == id && pr_card::is_pr(c)) {
            // Without a head commit seen, nothing is merged.
            return self.answer_pr_card(id, option, Seen::default(), cx);
        }
        let (tx, rx) = flume::bounded(1);
        let told: Done<Card> = Box::new(move |result| {
            let _ = tx.send(result.is_ok_and(|done| !done.is_open()));
        });
        self.answer_card_telling(id, option, text, None, told, cx);
        rx
    }

    /// The one way a card other than a pull request's is answered, here and from a phone (`from`,
    /// its name). `told` is not called when the same answer is already on its way.
    pub(crate) fn answer_card_telling(
        &mut self,
        id: &str,
        option: &str,
        text: Option<String>,
        from: Option<String>,
        told: Done<Card>,
        cx: &mut Context<Self>,
    ) {
        let Some((ws, _)) = self.context.clone() else {
            return told(Err("no Workspace is open".into()));
        };
        let Some(turn) = self.card_state.card_writes.begin(id, option) else {
            return;
        };
        let write = turn.id;
        let (dirs, card, key) = (self.dirs.clone(), id.to_owned(), option.to_owned());
        let job = cx.background_spawn(turn.run(move || {
            let store = CardStore::new(dirs.cards_file());
            // The user answered, whatever environment Kiln was started from.
            let mut done = answer_card(&ws, &dirs, &card, &key, text.as_deref(), false)
                .map_err(|e| answered_elsewhere(&store, &card, e.to_string()))?;
            if let Some(from) = &from {
                mark_answered(&store, &mut done, from);
            }
            let deliveries = DeliveryStore::for_dirs(&dirs).load().unwrap_or_default();
            Ok::<_, String>((done, deliveries))
        }));
        let (id, option) = (id.to_owned(), option.to_owned());
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |a, cx| {
                a.card_state.card_writes.finish(write);
                told(
                    result
                        .as_ref()
                        .map(|(done, _)| done.clone())
                        .map_err(String::clone),
                );
                match result {
                    Ok((done, deliveries)) => {
                        let accepted =
                            option == "accept" && kiln_core::review::cards::is_finding(&done);
                        a.card_writes_done += 1;
                        if let Some(c) = a.cards.iter_mut().find(|c| c.id == id) {
                            c.meta = done.meta.clone();
                            c.resolved = done.resolved.clone();
                        }
                        let answered = done.meta["type"] == DECISION_META;
                        a.deliveries = deliveries;
                        // A yes is kept in local app data, which no file watcher sees.
                        if option == kiln_core::ticket::AGENT_READY_YES
                            && kiln_core::ticket::is_agent_ready_request(&done)
                        {
                            cx.emit(AreaEvent::TicketsChanged);
                        }
                        a.notice = if answered || accepted {
                            a.pump_deliveries(None);
                            let said = if answered { "Answered" } else { "Accepted" };
                            Some(resolved_notice(said, a.delivery_view(&id).as_ref()))
                        } else {
                            (option == "attach")
                                .then(|| "Result attached to the Working Doc.".to_owned())
                        };
                    }
                    Err(e) => a.notice = Some(format!("Could not resolve the card: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Merge or Discard on the pull request card `id`, by a user who saw `seen`.
    /// It runs beside the card writes, which up to six `gh` calls must not hold up, and only one
    /// at a time per card. The receiver gets whether the card is resolved; a call turned away
    /// gets nothing.
    pub fn answer_pr_card(
        &mut self,
        id: &str,
        option: &str,
        seen: Seen,
        cx: &mut Context<Self>,
    ) -> flume::Receiver<bool> {
        let (tx, rx) = flume::bounded(1);
        let told: Done<Card> = Box::new(move |result| {
            // The card may come back open, with a note.
            let _ = tx.send(result.is_ok_and(|done| !done.is_open()));
        });
        self.answer_pr_telling(id, option, seen, None, told, cx);
        rx
    }

    /// The one way a pull request card is answered, here and from a phone (`from`, its name).
    /// `told` is not called when a call for the card is already on its way.
    pub(crate) fn answer_pr_telling(
        &mut self,
        id: &str,
        option: &str,
        seen: Seen,
        from: Option<String>,
        told: Done<Card>,
        cx: &mut Context<Self>,
    ) {
        if !self.card_state.pr_sends.insert(id.to_owned()) {
            return;
        }
        let (dirs, gh) = (self.dirs.clone(), github(cx));
        let (id, option) = (id.to_owned(), option.to_owned());
        let (card, key) = (id.clone(), option.clone());
        let job = cx.background_spawn(async move {
            let store = CardStore::new(dirs.cards_file());
            if from.is_some() {
                still_open(&store, &card).map_err(|e| answered_elsewhere(&store, &card, e))?;
            }
            let mut done =
                answer_pr(&store, &card, &key, &seen, gh.as_ref()).map_err(|e| e.to_string())?;
            // Not when GitHub turns out to have ended it some other way.
            let chosen = done.resolved.as_ref().is_some_and(|r| r.option_key == key);
            if let Some(from) = from.filter(|_| chosen) {
                mark_answered(&store, &mut done, &from);
            }
            Ok::<_, String>(done)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            told(result.clone());
            let _ = this.update(cx, |a, cx| {
                a.card_state.pr_sends.remove(&id);
                match result {
                    Ok(done) => {
                        let facts = pr_card::PrFacts::of(&done);
                        a.notice = match facts.and_then(|f| f.note) {
                            Some(note) if done.is_open() => Some(note),
                            _ => None,
                        };
                        a.card_writes_done += 1;
                        if let Some(c) = a.cards.iter_mut().find(|c| c.id == id) {
                            *c = done;
                        }
                    }
                    Err(e) => a.notice = Some(format!("Could not resolve the card: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Brings the open pull request card `id` up to date with GitHub, off the UI thread and
    /// beside the card writes, which a slow `gh` must not hold up. The receiver gets whether
    /// the card is resolved now, or why GitHub could not be asked.
    pub fn refresh_pr_card(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
    ) -> flume::Receiver<Result<bool, String>> {
        let (tx, rx) = flume::bounded(1);
        let (dirs, card, gh) = (self.dirs.clone(), id.to_owned(), github(cx));
        let job = cx.background_spawn(async move {
            let store = CardStore::new(dirs.cards_file());
            pr_card::refresh(&store, &card, gh.as_ref()).map_err(|e| e.to_string())
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |a, cx| {
                let _ = tx.send(result.map(|done| {
                    let resolved = !done.is_open();
                    a.card_writes_done += 1;
                    if let Some(c) = a.cards.iter_mut().find(|c| c.id == done.id)
                        && (c.is_open() || resolved)
                    {
                        *c = done;
                    }
                    resolved
                }));
                cx.notify();
            });
        })
        .detach();
        rx
    }

    /// Chat on a card: shows `session` in a pane while the card panel stays, resuming its
    /// conversation in a pane beside the focused one if it has ended and no running Session has
    /// that conversation already. The receiver gets whether a Session is shown.
    pub fn chat_session(
        &mut self,
        window: WindowId,
        session: Option<&str>,
        cx: &mut Context<Self>,
    ) -> flume::Receiver<bool> {
        let (tx, rx) = flume::bounded(1);
        let record = session.and_then(|s| self.sessions.iter().find(|r| r.id == s));
        let Some(record) = record.cloned() else {
            self.set_notice("That card has no Session to chat with.".into(), cx);
            return rx;
        };
        let id = record.id.to_string();
        if record.state != SessionState::Ended {
            let _ = tx.send(self.show_running(window, &id, cx));
            return rx;
        }
        let Some((ws, settings)) = self.context.clone() else {
            return rx;
        };
        let running: Vec<String> = self
            .sessions
            .iter()
            .filter(|s| s.state != SessionState::Ended && s.workspace == self.workspace_key)
            .map(|s| s.id.to_string())
            .collect();
        let first_only = record.account.is_none();
        let dirs = self.dirs.clone();
        // The conversation, and the running Session that has it already.
        let find = cx.background_spawn({
            let dirs = dirs.clone();
            let id = record.id.to_string();
            async move {
                let conversation_of = |id: &str| kiln_core::restore::conversation(&dirs, id).id;
                let conversation =
                    conversation_of(&id).ok_or("it has no conversation to resume")?;
                let other = running
                    .into_iter()
                    .find(|s| conversation_of(s).as_ref() == Some(&conversation));
                Ok::<_, &str>((conversation, other))
            }
        });
        cx.spawn(async move |this, cx| {
            let found = find.await;
            let started = this.update(cx, |a, cx| {
                let conversation = match found {
                    Ok((_, Some(other))) => {
                        let _ = tx.send(a.show_running(window, &other, cx));
                        return None;
                    }
                    Ok((conversation, None)) => conversation,
                    Err(e) => {
                        a.set_notice(format!("Could not resume the Session: {e}"), cx);
                        let _ = tx.send(false);
                        return None;
                    }
                };
                let session = id.clone();
                if a.hold_for_account(first_only, None, cx, move |a, cx| {
                    a.chat_session(window, Some(&session), cx);
                }) {
                    let _ = tx.send(false);
                    return None;
                }
                let open = |t| a.windows.pane_of(t).is_some();
                match cx.default_global::<PrLinks>().claim(&conversation, open) {
                    Claim::Starting => return None,
                    Claim::Shown(terminal) => {
                        a.show_numbered(window, terminal, cx);
                        let _ = tx.send(true);
                        return None;
                    }
                    Claim::Start => {}
                }
                let resume = conversation.clone();
                let first_account = a.first_account.clone();
                let old = record.id.clone();
                let shell = a.new_shell();
                let job = cx.background_spawn(async move {
                    let hook = default_hook_path().map_err(|e| e.to_string())?;
                    let opts = StartOptions {
                        id: Some(SessionId::generate()),
                        shell: Some(shell),
                        resume: Some(resume),
                        account: SessionId::parse(&old)
                            .ok()
                            .and_then(|id| kiln_core::session::account_of(&dirs, &id)),
                        first_account,
                        ..StartOptions::default()
                    };
                    let cwd = PathBuf::from(&record.cwd);
                    prepare_session_opts(&ws, &dirs, &settings, &hook, record.binding, &cwd, &opts)
                        .map_err(|e| e.to_string())
                });
                Some((conversation, job, tx))
            });
            let Ok(Some((conversation, job, tx))) = started else {
                return;
            };
            let prepared = job.await;
            let _ = this.update(cx, |a, cx| {
                cx.default_global::<PrLinks>().resumed.remove(&conversation);
                let shown = prepared.and_then(|p| {
                    let opened = a.open_session_beside(window, &p, cx);
                    opened.inspect_err(|e| p.failed(e))
                });
                let shown = match shown {
                    Ok(terminal) => {
                        let links = cx.default_global::<PrLinks>();
                        links.resumed.insert(conversation, Some(terminal));
                        true
                    }
                    Err(e) => {
                        a.set_notice(format!("Could not resume the Session: {e}"), cx);
                        false
                    }
                };
                let _ = tx.send(shown);
            });
        })
        .detach();
        rx
    }

    /// Shows the terminal of the running Session `id`, or says why it cannot.
    fn show_running(&mut self, window: WindowId, id: &str, cx: &mut Context<Self>) -> bool {
        let Some(Some(terminal)) = self.living_terminal(id) else {
            self.set_notice(
                "That Session is running, but not in a terminal of this Kiln.".into(),
                cx,
            );
            return false;
        };
        self.show_numbered(window, terminal, cx);
        true
    }

    fn open_session_beside(
        &mut self,
        window: WindowId,
        prepared: &PreparedSession,
        cx: &mut Context<Self>,
    ) -> Result<TerminalId, String> {
        let window = self.open_window_or_main(window);
        let (terminal, spec) = self.spawn_session(prepared, cx)?;
        if !self.open_beside(window, Tab { terminal, spec }) {
            self.forget_terminal(terminal);
            return Err("could not add the pane".into());
        }
        self.after_change(cx);
        Ok(terminal)
    }

    /// Whether a card is still being resolved.
    pub fn saving_cards(&self) -> bool {
        self.card_state.card_writes.busy() || !self.card_state.pr_sends.is_empty()
    }

    /// "Open" on a card: the Session's tab when it runs here, else the Ticket's detail.
    /// True when it asked for the Ticket.
    pub fn open_card(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let Some(card) = self.cards.iter().find(|c| c.id == id).cloned() else {
            return false;
        };
        if let Some(s) = &card.session
            && let Some(chip) = self.chips().into_iter().find(|c| c.session == s.as_str())
        {
            self.focus_chip(&chip, cx);
            return false;
        }
        match &card.ticket {
            Some(t) => self.open_ticket(t, cx),
            None => {
                self.notice = Some("That card has no Ticket or running Session to open.".into())
            }
        }
        cx.notify();
        card.ticket.is_some()
    }

    /// The diff sidebar, with the terminal of the card's Session in front when it is open.
    pub fn show_card_diff(&mut self, id: &str, cx: &mut Context<Self>) {
        let session = self.cards.iter().find(|c| c.id == id);
        let session = session.and_then(|c| c.session.as_ref());
        let terminal = session.and_then(|s| self.session_terminal(s.as_str()));
        match terminal {
            Some((_, terminal)) => {
                self.activate(terminal, cx);
                cx.emit(AreaEvent::ShowDiff);
            }
            None => {
                self.notice =
                    Some("That card's Session is not open, so its diff is not shown.".into());
                cx.notify();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kiln_core::usage::UsageReport;

    #[test]
    fn one_conversation_is_resumed_once() {
        let mut links = PrLinks::default();
        let terminal = TerminalId(1);
        assert_eq!(links.claim("talk", |_| true), Claim::Start);
        assert_eq!(links.claim("talk", |_| true), Claim::Starting);
        assert_eq!(links.claim("other", |_| true), Claim::Start);
        links.resumed.insert("talk".into(), Some(terminal));
        assert_eq!(links.claim("talk", |_| true), Claim::Shown(terminal));
        // Its pane was closed, so it is resumed again.
        assert_eq!(links.claim("talk", |_| false), Claim::Start);
    }

    #[test]
    fn a_phone_reads_the_limits_of_each_account() {
        let limits = Limits {
            five_hour: Some(kiln_core::usage::Limit {
                used_percentage: 61,
                resets_at: None,
            }),
            ..Limits::default()
        };
        let part = |limits| UsageReport {
            limits,
            ..UsageReport::default()
        };
        let report = UsageReport {
            accounts: [
                (None, part(Limits::default())),
                (Some("gone".to_owned()), part(limits)),
                (Some("idle".to_owned()), part(Limits::default())),
            ]
            .into(),
            ..UsageReport::default()
        };
        assert_eq!(
            account_limits(&report, &[], &[]),
            [
                (None, Limits::default()),
                (Some("A removed account".to_owned()), limits),
            ]
        );
    }
}
