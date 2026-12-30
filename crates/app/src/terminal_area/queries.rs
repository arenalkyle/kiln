use std::path::Path;

use super::*;

impl TerminalArea {
    /// The header of a terminal tab, once it was read.
    pub fn header(&self, id: TerminalId) -> Option<&Header> {
        self.headers.get(&id)
    }

    /// The plan of the Session in terminal `id`, as of the last poll.
    pub fn plan(&self, id: TerminalId) -> Option<&Plan> {
        self.polling.plans.get(&id)
    }

    /// What the Sessions left running (38.2).
    pub fn left_running(&self) -> &Running {
        &self.running
    }

    /// What the last poll read for the usage lines.
    pub fn usage_totals(&self) -> &Usage {
        &self.polling.usage_totals
    }

    /// The Sessions view of `window` shows this card open, or none.
    pub fn show_usage_card(&mut self, window: WindowId, session: Option<String>) {
        match session {
            Some(id) => self.polling.usage_card = Some((window, id)),
            None => {
                if self
                    .polling
                    .usage_card
                    .as_ref()
                    .is_some_and(|(w, _)| *w == window)
                {
                    self.polling.usage_card = None;
                }
            }
        }
    }

    pub fn set_sidebar_hidden(&mut self, hidden: bool) {
        self.polling.sidebar_hidden = hidden;
    }

    /// Every Session in the index as of the last poll (all Workspaces).
    pub fn sessions(&self) -> &[SessionRecord] {
        &self.sessions
    }

    /// Shows a written tick at once; the next poll reads the file again.
    pub(crate) fn set_plan_tick(
        &mut self,
        path: &Path,
        n: usize,
        ticked: bool,
        cx: &mut Context<Self>,
    ) {
        for plan in self.polling.plans.values_mut() {
            plan.set_ticked(path, n, ticked);
        }
        cx.notify();
    }

    pub(crate) fn workspace(&self) -> Option<&Workspace> {
        self.context.as_ref().map(|(ws, _)| ws)
    }

    /// The Sessions with a live card, in the order the cards are listed.
    pub fn session_card_records(&self) -> Vec<&SessionRecord> {
        if self.context.is_none() {
            return Vec::new();
        }
        crate::live_card::listed(
            &self.sessions,
            &self.workspace_key,
            std::process::id(),
            OffsetDateTime::now_utc(),
            |id| self.session_terminal(id).map(|(n, _)| n),
            self.card_state.asked_session.as_deref(),
        )
    }

    /// The Session of this Workspace the Sessions view was asked for, however old: it has a card
    /// until the panel closes.
    pub fn ask_session(&mut self, session: &str) {
        self.card_state.asked_session = Some(session.to_owned());
    }

    /// The terminal of `session` while it lives, `Some(None)` once it has none; `None` when this
    /// Workspace has no such Session.
    pub fn living_terminal(&self, session: &str) -> Option<Option<TerminalId>> {
        let record = self
            .sessions
            .iter()
            .find(|s| s.id == session && s.workspace == self.workspace_key)?;
        Some(
            (record.state != SessionState::Ended)
                .then(|| self.session_terminal(session).map(|(_, t)| t))
                .flatten(),
        )
    }

    /// The Ticket sidebar is off screen: collapsed, or closed for room.
    pub fn sidebar_hidden(&self) -> bool {
        self.polling.sidebar_hidden
    }

    pub fn cards(&self) -> &[Card] {
        &self.cards
    }

    pub fn dirs(&self) -> &Dirs {
        &self.dirs
    }

    /// One chip per running Session of this process (see [`chips::build`]).
    pub fn chips(&self) -> Vec<Chip> {
        if self.context.is_none() {
            return Vec::new();
        }
        let mut chips = chips::build(
            &self.sessions,
            &self.workspace_key,
            std::process::id(),
            &self.windows,
            &self.polling.titles,
        );
        if !self.tickets_enabled() {
            chips.iter_mut().for_each(Chip::hide_ticket);
        }
        chips
    }

    /// Whether Settings has Tickets on.
    pub fn tickets_enabled(&self) -> bool {
        self.context
            .as_ref()
            .is_some_and(|(_, s)| s.tickets_enabled)
    }

    /// Usage totals, limits and each Session's statusline reading, as of the last poll.
    pub fn usage(&self) -> &UsageReport {
        &self.usage
    }

    /// The status bar's chips now (see [`ticker_model::build`]).
    pub fn ticker_items(&self) -> Vec<TickerItem> {
        self.with_ticker_input(ticker_model::build)
    }

    /// Sessions that wait on the user, longest wait first.
    pub fn needs_you(&self) -> Vec<NeedsRow> {
        self.with_ticker_input(ticker_model::needs_you)
    }

    /// Tickets that wait on you; none while Tickets are off.
    pub fn tickets_awaiting(&self) -> Vec<TicketRow> {
        self.with_ticker_input(ticker_model::tickets_awaiting)
    }

    /// What each chip holds, once a poll has come in.
    pub fn chip_keys(&self) -> Option<ChipKeys> {
        self.polling
            .polled
            .then(|| self.with_ticker_input(ticker_model::chip_keys))
    }

    pub(super) fn with_ticker_input<T>(&self, f: impl FnOnce(&TickerInput<'_>) -> T) -> T {
        let chips = self.chips();
        let waiting = chips
            .iter()
            .filter_map(|c| Some((c.session.clone(), self.waiting_for(c.terminal)?)))
            .collect();
        let unseen: Vec<String> = self.inbox().iter().map(|e| e.id.clone()).collect();
        f(&TickerInput {
            chips: &chips,
            attention: &self.attention,
            waiting: &waiting,
            cards: &self.cards,
            unseen: &unseen,
            tickets: self.tickets_enabled(),
        })
    }
}
