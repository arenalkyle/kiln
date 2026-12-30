use super::*;

/// The system's shell. The e2e tests have a neutral one, as their screenshots are published.
fn system_shell() -> ShellSpec {
    #[cfg(test)]
    return crate::e2e::neutral_shell();
    #[cfg(not(test))]
    kiln_core::terminal::default_shell()
}

#[derive(Default)]
pub(super) struct State {
    pub(super) dimmed: DimmedPanes,
}

impl TerminalArea {
    /// At `let tickets = this.tickets_enabled();`: Only documents, diffs and files come back by
    /// themselves; terminals wait for a click.
    pub(super) fn reopen_tabs(&mut self, cx: &mut Context<Self>) {
        let tickets = self.tickets_enabled();
        let (open, held) = restorable_tabs(load_open_tabs(&self.dirs), tickets);
        self.file_state.held_tabs = held;
        for spec in open {
            if let Some(terminal) = self.spawn_terminal(&spec, cx) {
                self.windows.add_tab(MAIN_WINDOW, Tab { terminal, spec });
            }
        }
    }

    /// The shell of Settings `shell`, `None` when that is blank.
    pub(super) fn chosen_shell(&self) -> Option<ShellSpec> {
        self.context
            .as_ref()
            .and_then(|(_, s)| launch::shell_spec(&s.shell))
    }

    /// The shell of a new terminal.
    pub(super) fn new_shell(&self) -> ShellSpec {
        self.chosen_shell().unwrap_or_else(system_shell)
    }

    /// The status bar items switched off.
    pub fn status_bar_hidden(&self) -> &[String] {
        if let Some(look) = &self.look {
            return &look.status_bar_hidden;
        }
        self.context
            .as_ref()
            .map_or(&[], |(_, s)| s.status_bar_hidden.as_slice())
    }

    pub fn status_bar_text(&self) -> u32 {
        if let Some(look) = &self.look {
            return look.status_bar_text;
        }
        self.context
            .as_ref()
            .map_or(DEFAULT_STATUS_BAR_TEXT, |(_, s)| s.status_bar_text)
    }

    /// The side of the window the Session bar is on.
    pub(crate) fn session_bar_side(&self) -> kiln_core::settings::Side {
        let saved = self.context.as_ref().map(|(_, s)| &s.panel_sides);
        let sides = self.look.as_ref().map(|l| &l.panel_sides).or(saved);
        sides.map_or(kiln_core::settings::Side::Left, |s| s.sessions)
    }

    /// The unsaved look of Settings, in place of the saved one.
    pub(crate) fn set_look(
        &mut self,
        look: Option<crate::settings_view::Look>,
        cx: &mut Context<Self>,
    ) {
        self.look = look;
        cx.notify();
    }

    pub(crate) fn take_look(&mut self) -> Option<crate::settings_view::Look> {
        self.look.take()
    }

    pub fn default_spec(&self) -> TabSpec {
        let chosen = self.chosen_shell();
        let shell = self.new_shell();
        let title = std::path::Path::new(&shell.program)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("shell")
            .to_string();
        TabSpec {
            title,
            program: chosen.as_ref().map(|s| s.program.clone()),
            args: chosen.map(|s| s.args).unwrap_or_default(),
            cwd: Some(self.cwd.clone()),
            doc: None,
            diff: None,
            file: None,
            graph: None,
        }
    }

    /// Remembers the open document and diff tabs of every window.
    pub(super) fn save_tabs(&mut self, cx: &mut Context<Self>) {
        let tabs = self
            .windows
            .terminal_ids()
            .into_iter()
            .filter_map(|id| self.windows.tab(id))
            .map(|t| &t.spec);
        if let Err(e) = save_open_tabs(&self.dirs, tabs.chain(&self.file_state.held_tabs)) {
            self.set_error(format!("Could not save the open tabs: {e}"), cx);
        }
    }

    /// Persists the open tabs, syncs OS windows, focuses the active terminal and repaints.
    pub(super) fn after_change(&mut self, cx: &mut Context<Self>) {
        self.save_tabs(cx);
        self.restore_changed(cx);
        self.sync_windows(cx);
        self.sync_browser_panels(cx);
        self.focus_active(cx);
        cx.notify();
    }

    pub fn numbers(&self) -> &Numbers {
        &self.numbers
    }

    #[cfg(test)]
    pub(crate) fn renumber(&mut self, terminals: &[(TerminalId, u32)]) {
        for &(terminal, _) in terminals {
            self.numbers.remove(terminal);
        }
        for &(terminal, number) in terminals {
            self.numbers.assign(terminal);
            self.numbers.restore(&[(terminal, Some(number))]);
        }
    }

    /// Whether a terminal is Claude or a shell now.
    pub fn kind(&self, id: TerminalId) -> Launch {
        let Some(t) = self.service.get(id) else {
            return Launch::Shell;
        };
        let detected = self.headers.get(&id).is_some_and(|h| h.claude);
        kind_of(t.is_alive(), t.agent_phase(), detected)
    }

    /// The panes drawn darkened: the unfocused ones of a split.
    pub fn dimmed_panes(&self) -> DimmedPanes {
        self.tabs.dimmed.clone()
    }

    /// The Settings the app runs with, once a Workspace is open.
    pub fn settings(&self) -> Option<Settings> {
        self.context.as_ref().map(|(_, s)| s.clone())
    }

    /// [`Self::settings`] with the bar items the windows show.
    pub(crate) fn shown_settings(&self) -> Option<Settings> {
        let mut s = self.settings()?;
        if let Some(look) = &self.look {
            look.show_bars(&mut s);
        }
        Some(s)
    }

    /// The terminal or document tab shown in the focused pane of `window`.
    pub fn active_terminal(&self, window: WindowId) -> Option<TerminalId> {
        let l = self.windows.layout(window)?;
        l.pane(l.focus())
            .and_then(kiln_core::layout::Pane::active_tab)
            .map(|t| t.terminal)
    }
}
