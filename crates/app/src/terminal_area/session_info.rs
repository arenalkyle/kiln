use super::events::AreaSummary;
use super::*;

/// Whether the terminal `s` names is one of this process (`own`). An ended Session without a
/// process could name another run's terminal.
pub(super) fn of_this_run(s: &SessionRecord, own: u32) -> bool {
    s.pid
        .map_or(s.state != SessionState::Ended, |pid| pid == own)
}

pub(super) struct State {
    /// Where a clicked notification reports its terminal.
    pub(super) clicked: flume::Sender<Option<TerminalId>>,
}

impl State {
    pub(super) fn new(cx: &mut Context<TerminalArea>) -> Self {
        let (clicked, clicks) = flume::unbounded();
        cx.spawn(async move |this, cx| {
            while let Ok(id) = clicks.recv_async().await {
                if this.update(cx, |a, acx| a.open_clicked(id, acx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self { clicked }
    }
}

impl TerminalArea {
    /// The number and terminal of a Session of this process whose terminal is still open.
    pub fn session_terminal(&self, session: &str) -> Option<(u32, TerminalId)> {
        let s = self.sessions.iter().find(|s| s.id == session)?;
        let own = std::process::id();
        if !of_this_run(s, own) {
            return None;
        }
        let terminal = TerminalId(s.terminal?);
        self.numbers
            .list()
            .into_iter()
            .find(|(_, t)| *t == terminal)
            .map(|(n, _)| (n, terminal))
    }

    /// The live Session of this process in terminal `id`.
    pub fn session_in(&self, id: TerminalId) -> Option<&SessionRecord> {
        let own = std::process::id();
        self.sessions.iter().rev().find(|s| {
            s.terminal == Some(id.0)
                && s.pid.is_none_or(|p| p == own)
                && s.state != SessionState::Ended
        })
    }

    /// What follows "Session " for `session`: its terminal's number while that terminal is open,
    /// else the end of its ID.
    pub fn session_name(&self, session: &str) -> String {
        self.session_terminal(session).map_or_else(
            || kiln_core::session::short_id(session).to_owned(),
            |(n, _)| n.to_string(),
        )
    }

    /// What names the closed `terminal`: its Session's Ticket, else the end of the Session's ID.
    /// `None` for a terminal that held no Session.
    pub(super) fn ended_name(&self, terminal: TerminalId) -> Option<String> {
        let own = std::process::id();
        let session = self
            .sessions
            .iter()
            .rev()
            .find(|s| s.terminal == Some(terminal.0) && of_this_run(s, own))?;
        Some(session.binding.id().map_or_else(
            || format!("Session {}", kiln_core::session::short_id(&session.id)),
            str::to_owned,
        ))
    }

    /// Every live Session's digest, as of the last poll.
    pub fn digests(&self) -> &HashMap<String, Digest> {
        &self.digests
    }

    /// A chip was clicked: select its Session's tab.
    pub fn focus_chip(&mut self, chip: &Chip, cx: &mut Context<Self>) {
        self.activate(chip.terminal, cx);
    }

    /// Where a Session's line leads: its terminal while it has one here, else its card.
    ///
    /// At `match self.living_terminal(session).flatten()`: Not `session_terminal`: an ended
    /// Session's terminal may host a newer one.
    pub fn show_session(&mut self, session: &str, cx: &mut Context<Self>) {
        match self.living_terminal(session).flatten() {
            Some(terminal) => self.show_numbered(MAIN_WINDOW, terminal, cx),
            None => {
                self.ask_session(session);
                cx.emit(AreaEvent::ShowSessionCard(session.to_owned()));
            }
        }
    }

    /// Asks the card panel for the card `id`.
    pub fn show_decision(&mut self, id: &str, cx: &mut Context<Self>) {
        cx.emit(AreaEvent::ShowCard(id.to_owned()));
    }

    /// Asks the sidebar to open a Ticket's detail.
    pub fn open_ticket(&mut self, id: &str, cx: &mut Context<Self>) {
        cx.emit(AreaEvent::OpenTicket(id.to_owned()));
    }

    /// The active tab of the focused pane of the focused window.
    pub fn focused_tab(&self) -> Option<Tab> {
        let l = self.windows.layout(self.windows.focused())?;
        l.pane(l.focus())?.active_tab().cloned()
    }

    pub(crate) fn attention(&self) -> &HashMap<String, SessionAttention> {
        &self.attention
    }

    pub(crate) fn clicked(&self) -> &flume::Sender<Option<TerminalId>> {
        &self.info.clicked
    }

    /// Shells found running a command before the header poll saw it: their id and the line.
    pub(crate) fn found_commands(&mut self, found: Vec<(TerminalId, Option<String>)>) {
        if found.is_empty() {
            return;
        }
        self.headers_epoch += 1;
        for (id, command) in found {
            let header = self.headers.entry(id).or_default();
            header.child = true;
            header.command = command;
        }
    }

    pub fn service(&self) -> &TerminalService {
        &self.service
    }

    pub fn windows(&self) -> &Windows {
        &self.windows
    }

    /// The main window's layout.
    pub fn layout(&self) -> &Layout {
        self.windows.main()
    }

    /// Where new shells start when no terminal says otherwise.
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    pub fn set_cwd(&mut self, cwd: PathBuf) {
        self.cwd = cwd;
    }

    /// The open Workspace and Settings, used to start Sessions.
    pub fn brief_context(&self) -> Option<(Workspace, Settings, Dirs)> {
        let (ws, settings) = self.context.clone()?;
        Some((ws, settings, self.dirs.clone()))
    }

    pub fn set_context(&mut self, ws: Workspace, settings: Settings) {
        self.workspace_key = workspace_key_of(&ws);
        self.context = Some((ws, settings));
        self.name_accounts();
    }

    pub fn view(&self, id: TerminalId) -> Option<&Entity<TerminalView>> {
        self.views.get(&id)
    }

    /// The OS window of a detached window, once opened.
    pub fn window_handle(&self, id: WindowId) -> Option<AnyWindowHandle> {
        self.window_state.handles.get(&id).copied()
    }

    pub fn summary(&self) -> AreaSummary {
        let ids: Vec<TerminalId> = self
            .windows
            .terminal_ids()
            .into_iter()
            .filter(|id| {
                !self.docs.contains_key(id)
                    && !self.diffs.contains_key(id)
                    && !self.graphs.contains_key(id)
                    && !self.files.contains_key(id)
            })
            .collect();
        AreaSummary {
            panes: self.windows.main().pane_count(),
            terminals: ids.len(),
            alive: ids
                .iter()
                .filter(|id| self.service.get(**id).is_some_and(|t| t.is_alive()))
                .count(),
            windows: self.windows.window_count(),
        }
    }

    pub fn terminal(&self, id: TerminalId) -> Option<kiln_core::terminal::TerminalHandle> {
        self.service.get(id)
    }

    #[cfg(test)]
    pub fn terminal_view(&self, id: TerminalId) -> Option<Entity<TerminalView>> {
        self.views.get(&id).cloned()
    }

    /// Short name of a window for buttons and titles.
    pub fn window_label(id: WindowId) -> String {
        if id == MAIN_WINDOW {
            "Main".to_string()
        } else {
            format!("Window {}", id.0)
        }
    }

    /// What Kiln named a Session it started (its Ticket), over the terminal's own title.
    pub fn session_label(&self, id: TerminalId) -> Option<&str> {
        self.session_labels.get(&id).map(String::as_str)
    }

    pub fn tab_label(&self, tab: &Tab) -> String {
        let handle = self.service.get(tab.terminal);
        let title = match self.session_labels.get(&tab.terminal) {
            Some(label) => label.clone(),
            None => handle
                .as_ref()
                .and_then(|h| h.title())
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| tab.spec.title.clone()),
        };
        match handle.and_then(|h| h.exit_status()) {
            Some(code) => format!("{title} (exited {code})"),
            None if self.unsaved.contains(&tab.terminal) => format!("\u{25cf} {title}"),
            None => title,
        }
    }
}
