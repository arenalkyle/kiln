//! Opening, answering and putting aside cards, and delivering the answers.

use super::*;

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
        if !self.deliveries.iter().any(Delivery::is_pending) && self.delivery_verdicts.is_empty() {
            return false;
        }
        let mut pump = std::mem::take(&mut self.delivery_pump);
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
        self.delivery_pump = pump;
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
                let changed = !r.sent.is_empty() || r.pending != self.delivery_verdicts;
                self.delivery_verdicts = r.pending;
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
            self.delivery_verdicts.get(card).copied(),
        ))
    }

    /// "Send now": tries the delivery at once, skipping the wait for an idle agent (never a
    /// permission prompt, a question, a shell or an ended Session).
    pub fn send_delivery_now(&mut self, card: &str, cx: &mut Context<Self>) {
        self.pump_deliveries(Some(card));
        let still = self.delivery_verdicts.get(card).copied();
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
                self.delivery_verdicts.remove(card);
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
            self.asked_session = None;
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

    /// Puts the open card `id` aside, or brings it back. Not an answer: it stays open.
    pub fn put_card_aside(&mut self, id: &str, on: bool, cx: &mut Context<Self>) {
        let op = if on { "put aside" } else { "bring back" };
        let Some(turn) = self.card_writes.begin(id, op) else {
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
            let _ = this.update(cx, |a, cx| {
                a.card_writes.finish(write);
                match result {
                    Ok(done) => {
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
        let (tx, rx) = flume::bounded(1);
        let Some((ws, _)) = self.context.clone() else {
            return rx;
        };
        let Some(turn) = self.card_writes.begin(id, option) else {
            return rx;
        };
        let write = turn.id;
        let (dirs, card, key) = (self.dirs.clone(), id.to_owned(), option.to_owned());
        let job = cx.background_spawn(turn.run(move || {
            // The user answered in the app, whatever environment Kiln was started from.
            let done = answer_card(&ws, &dirs, &card, &key, text.as_deref(), false)
                .map_err(|e| e.to_string())?;
            let deliveries = DeliveryStore::for_dirs(&dirs).load().unwrap_or_default();
            Ok::<_, String>((done, deliveries))
        }));
        let (id, option) = (id.to_owned(), option.to_owned());
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |a, cx| {
                a.card_writes.finish(write);
                let _ = tx.send(result.is_ok());
                match result {
                    Ok((done, deliveries)) => {
                        let accepted =
                            option == "accept" && kiln_core::review::cards::is_finding(&done);
                        if let Some(c) = a.cards.iter_mut().find(|c| c.id == id) {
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
        rx
    }

    /// Whether a card is still being resolved.
    pub fn saving_cards(&self) -> bool {
        self.card_writes.busy()
    }

    /// "Open" on a card: the Session's tab when it runs here, else the Ticket's detail.
    pub fn open_card(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(card) = self.cards.iter().find(|c| c.id == id).cloned() else {
            return;
        };
        if let Some(s) = &card.session
            && let Some(chip) = self.chips().into_iter().find(|c| c.session == s.as_str())
        {
            self.focus_chip(&chip, cx);
            return;
        }
        match &card.ticket {
            Some(t) => self.open_ticket(t, cx),
            None => {
                self.notice = Some("That card has no Ticket or running Session to open.".into())
            }
        }
        cx.notify();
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
