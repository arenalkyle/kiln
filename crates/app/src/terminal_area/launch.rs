//! Starting terminals: shells, Sessions, new tabs and splits.

use gpui::{Hsla, Task};
use kiln_core::fresh::{self, Reason};
use kiln_core::session::{account_of, split_command};

use crate::accounts_model::{colour, users_first};
use crate::start_box::account_label;

use super::*;

/// What "Continue fresh" holds between polls.
#[derive(Default)]
pub(crate) struct Fresh {
    /// Read at the first poll.
    store: Option<fresh::Store>,
    /// The suggestions on screen, by Session.
    offers: HashMap<String, Offer>,
    pending: Vec<Pending>,
}

/// A suggestion to continue a Session in a fresh one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Offer {
    pub reason: Reason,
    /// The tokens in its context.
    pub tokens: u64,
}

/// A press whose first message is not in its new Session's prompt yet.
struct Pending {
    old: String,
    /// `None` while the message is being built.
    new: Option<String>,
    message: String,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) next_doc: u64,
    /// Sessions asked for by [`TerminalArea::start_session`] whose tab is not open yet.
    pub(super) starting_for: Vec<(Binding, SessionId)>,
    /// The bar's Claude button is still starting one.
    pub(super) claude_starting: bool,
    /// A shell in a further account is still being started.
    pub(super) shell_starting: bool,
    pub(super) fresh: Fresh,
}

impl TerminalArea {
    /// The suggestion for `session`, as of the last poll.
    pub(crate) fn fresh_offer(&self, session: &str) -> Option<Offer> {
        self.launching.fresh.offers.get(session).copied()
    }

    /// "Continued in Session 4", once another Session took over from `session`.
    pub(crate) fn continued_label(&self, session: &str) -> Option<String> {
        let new = self.launching.fresh.store.as_ref()?.continued_in(session)?;
        Some(format!("Continued in Session {}", self.session_name(new)))
    }

    fn fresh_reasons(&self, record: &SessionRecord) -> Option<(Vec<Reason>, u64)> {
        let (_, settings) = self.context.as_ref()?;
        let status = self.usage.statuses.get(&record.id)?;
        let tokens = status.context_tokens?;
        let idle = record.state == SessionState::Running
            && self.session_terminal(&record.id).is_some()
            && self.attention.get(&record.id).is_some_and(|a| {
                a.idle
                    && !a.cleared
                    && a.open_tools == 0
                    && a.waiting
                        .as_ref()
                        .is_none_or(|w| w.kind != kiln_core::attention::WaitKind::Permission)
            });
        let reasons = fresh::reasons(
            settings,
            &fresh::State {
                idle,
                tokens: Some(tokens),
                model: status.model_arg.as_deref(),
                cache_expires: status.cache.as_ref().and_then(|c| c.expires_at),
                now: OffsetDateTime::now_utc().unix_timestamp(),
            },
        );
        Some((reasons, tokens))
    }

    fn fresh_offers(&self) -> HashMap<String, Offer> {
        let Some(store) = &self.launching.fresh.store else {
            return HashMap::new();
        };
        self.sessions
            .iter()
            .filter(|s| !self.launching.fresh.pending.iter().any(|p| p.old == s.id))
            .filter_map(|s| {
                let (reasons, tokens) = self.fresh_reasons(s)?;
                let reason = store.open_reason(&s.id, &reasons)?;
                Some((s.id.clone(), Offer { reason, tokens }))
            })
            .collect()
    }

    /// Run by each poll: types waiting messages and updates the suggestions. True when what is
    /// shown changed.
    pub(super) fn fresh_tick(&mut self, cx: &mut Context<Self>) -> bool {
        if self.launching.fresh.store.is_none() {
            self.launching.fresh.store = Some(fresh::Store::load(&self.dirs));
        }
        let typed = self.type_fresh_messages(cx);
        let offers = self.fresh_offers();
        let changed = offers != self.launching.fresh.offers;
        self.launching.fresh.offers = offers;
        typed || changed
    }

    /// Closes the suggestion of `session`, for good for the reasons that hold now.
    pub(crate) fn close_fresh(&mut self, session: &str, cx: &mut Context<Self>) {
        let record = self.sessions.iter().find(|s| s.id == session);
        let Some((reasons, _)) = record.and_then(|r| self.fresh_reasons(r)) else {
            return;
        };
        if let Some(store) = &mut self.launching.fresh.store {
            store.close(session, &reasons);
        }
        self.save_fresh(cx);
        self.launching.fresh.offers.remove(session);
        cx.notify();
    }

    fn save_fresh(&mut self, cx: &mut Context<Self>) {
        if let Some(store) = &self.launching.fresh.store
            && let Err(e) = store.save(&self.dirs)
        {
            self.set_notice(format!("Could not remember that: {e}"), cx);
        }
    }

    /// Starts a Session beside `session`, with its folder, account, model and Ticket, and puts
    /// a message about the old one in its prompt, not sent.
    pub(crate) fn continue_fresh(
        &mut self,
        window: WindowId,
        session: &str,
        cx: &mut Context<Self>,
    ) {
        if self
            .launching
            .fresh
            .pending
            .iter()
            .any(|p| p.old == session)
        {
            return;
        }
        let Some((ws, settings)) = self.context.clone() else {
            return;
        };
        let Some(record) = self.sessions.iter().find(|s| s.id == session).cloned() else {
            return;
        };
        let model = self
            .usage
            .statuses
            .get(session)
            .and_then(|s| s.model_arg.clone());
        let digest = self.digests.get(session).cloned().unwrap_or_default();
        let cards = self.cards.clone();
        let dirs = self.dirs.clone();
        let old = session.to_owned();
        self.launching.fresh.offers.remove(session);
        self.launching.fresh.pending.push(Pending {
            old: old.clone(),
            new: None,
            message: String::new(),
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (message, account, record) = cx
                .background_executor()
                .spawn(async move {
                    let tickets = settings.tickets_enabled;
                    let facts = fresh::gather(&ws, &dirs, &record, &digest, &cards, tickets);
                    let account = SessionId::parse(&record.id)
                        .ok()
                        .and_then(|id| account_of(&dirs, &id));
                    (fresh::message(&facts), account, record)
                })
                .await;
            let _ = this.update(cx, |a, cx| {
                let started = a.context.clone().map(|(_, settings)| {
                    let opts = StartOptions {
                        shell: Some(a.new_shell()),
                        account,
                        model,
                        ..StartOptions::default()
                    };
                    let cwd = PathBuf::from(&record.cwd);
                    a.launch_session(window, &settings, record.binding.clone(), cwd, opts, cx)
                });
                match started {
                    Some(Ok(id)) => {
                        if let Some(p) = a.launching.fresh.pending.iter_mut().find(|p| p.old == old)
                        {
                            p.new = Some(id.to_string());
                            p.message = message;
                        }
                        a.relink_ghost(&old, &id.to_string(), cx);
                    }
                    failed => {
                        a.launching.fresh.pending.retain(|p| p.old != old);
                        if let Some(Err(e)) = failed {
                            a.set_notice(format!("Could not start a Session: {e}"), cx);
                        }
                    }
                }
            });
        })
        .detach();
    }

    /// Pastes each waiting message once its new Session can take it, and marks the old Session.
    /// Gives up when the new one did not start or ended, or, with a notice, has been typed into.
    fn type_fresh_messages(&mut self, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        let mut at = 0;
        while at < self.launching.fresh.pending.len() {
            let p = &self.launching.fresh.pending[at];
            let Some(new) = p.new.clone() else {
                at += 1;
                continue;
            };
            let old = p.old.clone();
            let open = self.restore.agents.values().any(|(s, _)| *s == new);
            if !open {
                if self.starting == 0 {
                    self.launching.fresh.pending.remove(at);
                } else {
                    at += 1;
                }
                continue;
            }
            let Some(record) = self.sessions.iter().find(|s| s.id == new) else {
                at += 1;
                continue;
            };
            // Only the user's typing and pastes are noted, never the launch command.
            let typed = record
                .terminal
                .is_some_and(|t| !deliver::Terminals::text_inputs(&self.service, t).is_empty());
            if record.state == SessionState::Ended {
                self.launching.fresh.pending.remove(at);
            } else if typed {
                self.launching.fresh.pending.remove(at);
                self.set_notice(
                    "The message about the earlier Session was not pasted: \
                     the new one was typed into."
                        .to_owned(),
                    cx,
                );
            } else if record.prompts > 0 {
                self.launching.fresh.pending.remove(at);
            } else if self.paste_fresh(record, &self.launching.fresh.pending[at].message) {
                self.launching.fresh.pending.remove(at);
                if let Some(store) = &mut self.launching.fresh.store {
                    store.continued(&old, &new);
                    self.save_fresh(cx);
                    changed = true;
                }
            } else {
                at += 1;
            }
        }
        changed
    }

    /// Pastes `message` into `record`'s prompt without sending it, when nothing there is asking.
    fn paste_fresh(&self, record: &SessionRecord, message: &str) -> bool {
        let Some(terminal) = record.terminal.map(TerminalId) else {
            return false;
        };
        let verdict = deliver::decide(&deliver::Facts {
            session: Some(record),
            attention: self.attention.get(&record.id),
            term: deliver::Terminals::facts(&self.service, terminal.0, &record.id),
            inputs: &deliver::Terminals::text_inputs(&self.service, terminal.0),
            own_pid: std::process::id(),
            now: OffsetDateTime::now_utc(),
            last_sent: None,
            force: false,
        });
        if record.state != SessionState::Running || verdict != Verdict::Send {
            return false;
        }
        let Some(terminal) = self.service.get(terminal) else {
            return false;
        };
        terminal.paste(&deliver::clean(message, fresh::MESSAGE_CHARS));
        true
    }
}

/// The shell that Settings `shell` asks for, `None` when blank. A path to a file may have spaces;
/// else the first word is the program. Without arguments a shell gets those of the system's.
pub(crate) fn shell_spec(command: &str) -> Option<ShellSpec> {
    let command = command.trim();
    let mut words = if Path::new(command).is_file() {
        vec![command.to_owned()]
    } else {
        split_command(command)
    };
    if words.is_empty() {
        return None;
    }
    let program = words.remove(0);
    if words.is_empty() {
        let name = Path::new(&program)
            .file_stem()
            .and_then(|s| s.to_str())
            .map(str::to_ascii_lowercase);
        words = match name.as_deref() {
            Some("pwsh" | "powershell") => vec!["-NoLogo".to_owned()],
            Some("bash" | "zsh" | "fish" | "sh") => vec!["-l".to_owned()],
            _ => Vec::new(),
        };
    }
    Some(ShellSpec {
        program,
        args: words,
    })
}

/// Whether `program` is a file, by its path or by its name on `PATH`.
fn is_there(program: &str) -> bool {
    if program.contains(['/', '\\']) {
        return Path::new(program).is_file();
    }
    let exe = if cfg!(windows) && Path::new(program).extension().is_none() {
        format!("{program}.exe")
    } else {
        program.to_owned()
    };
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(&exe).is_file()))
}

/// Why the shell of `command` cannot be started, `None` when it can or `command` is blank.
pub(crate) fn missing_shell(command: &str) -> Option<String> {
    let shell = shell_spec(command)?;
    (!is_there(&shell.program)).then(|| format!("There is no shell \"{}\"", shell.program))
}

/// The shells on this PC that the Settings page offers by name.
pub(crate) fn found_shells() -> Vec<&'static str> {
    let known: &[&str] = if cfg!(windows) {
        &["pwsh", "powershell", "cmd", "nu"]
    } else {
        &["bash", "zsh", "fish", "sh", "pwsh", "nu"]
    };
    known
        .iter()
        .copied()
        .filter(|name| is_there(name))
        .collect()
}

impl TerminalArea {
    pub(super) fn spawn_terminal(
        &mut self,
        spec: &TabSpec,
        cx: &mut Context<Self>,
    ) -> Option<TerminalId> {
        if let Some(path) = &spec.doc {
            let id = TerminalId(DOC_TAB_BASE + self.launching.next_doc);
            self.launching.next_doc += 1;
            let view = cx.new(|cx| DocView::new(path, cx));
            cx.subscribe(&view, |this, _, ev: &OpenPath, cx| this.open_at(ev, cx))
                .detach();
            cx.subscribe(&view, |this, _, ev: &OpenSource, cx| {
                this.open_source(&ev.0, cx)
            })
            .detach();
            let sub = cx.subscribe(&view, move |this, _, ev: &FileEvent, cx| {
                this.file_event(id, ev, cx)
            });
            self.docs.insert(id, view);
            self.subs.insert(id, sub);
            return Some(id);
        }
        if let Some(target) = &spec.diff {
            let id = TerminalId(DOC_TAB_BASE + self.launching.next_doc);
            self.launching.next_doc += 1;
            let ws = self.context.as_ref().map(|(ws, _)| ws.clone());
            let (dirs, area) = (self.dirs.clone(), cx.entity().downgrade());
            let target = target.clone();
            self.diffs
                .insert(id, cx.new(|cx| DiffView::new(target, ws, dirs, area, cx)));
            return Some(id);
        }
        if let Some(ticket) = &spec.graph {
            let ticket = kiln_core::ticket::TicketId::parse(ticket).ok()?;
            let id = TerminalId(DOC_TAB_BASE + self.launching.next_doc);
            self.launching.next_doc += 1;
            let area = cx.entity();
            self.graphs
                .insert(id, cx.new(|cx| GraphView::new(ticket, area, cx)));
            return Some(id);
        }
        if let Some(path) = &spec.file {
            let id = TerminalId(DOC_TAB_BASE + self.launching.next_doc);
            self.launching.next_doc += 1;
            let dirs = self.dirs.clone();
            let view = cx.new(|cx| FileView::new(path, dirs, cx));
            let sub = cx.subscribe(&view, move |this, _, ev: &FileEvent, cx| {
                this.file_event(id, ev, cx)
            });
            self.files.insert(id, view);
            self.subs.insert(id, sub);
            return Some(id);
        }
        let sp = SpawnSpec {
            program: spec.program.clone(),
            args: spec.args.clone(),
            cwd: spec.cwd.clone().or_else(|| Some(self.cwd.clone())),
            env: Vec::new(),
            env_remove: Vec::new(),
            size: GridSize::DEFAULT,
        };
        match self.spawn_spec(sp, cx) {
            Ok(id) => Some(id),
            Err(e) => {
                self.notice = Some(format!("Could not start a terminal: {e}"));
                None
            }
        }
    }

    fn spawn_spec(
        &mut self,
        mut sp: SpawnSpec,
        cx: &mut Context<Self>,
    ) -> Result<TerminalId, String> {
        if let Some((_, settings)) = &self.context {
            sp.env
                .extend(settings.terminal_env(|k| std::env::var_os(k).is_some()));
        }
        #[cfg(test)]
        crate::e2e::neutral_spawn(&mut sp);
        let id = self.service.spawn(sp).map_err(|e| e.to_string())?;
        let handle = self.service.get(id).ok_or("terminal vanished")?;
        let view = self.terminal_view_of(handle, cx);
        let sub = cx.subscribe(&view, move |this, _, _: &TerminalChanged, cx| {
            this.terminal_signals(id, cx);
            this.stop_browser_of_ended(id, cx);
            cx.notify();
        });
        cx.subscribe(&view, |this, _, ev: &OpenPath, cx| this.open_at(ev, cx))
            .detach();
        self.views.insert(id, view);
        self.subs.insert(id, sub);
        self.numbers.assign(id);
        Ok(id)
    }

    /// A new view of a terminal, its notices shown in the notice line.
    pub(super) fn terminal_view_of(
        &self,
        handle: TerminalHandle,
        cx: &mut Context<Self>,
    ) -> Entity<TerminalView> {
        let pasted = self.dirs.pasted_dir();
        let view = cx.new(|cx| TerminalView::new(handle, pasted, cx));
        cx.subscribe(&view, |this, _, notice: &TerminalNotice, cx| {
            this.set_notice(notice.0.clone(), cx);
        })
        .detach();
        view
    }

    pub fn new_tab(&mut self, window: WindowId, cx: &mut Context<Self>) {
        let Some(account) = self.account_in_front(window) else {
            let spec = self.default_spec();
            self.open_tab(window, spec, cx);
            return;
        };
        let folder = self.cwd.clone();
        self.account_shell(folder, account, cx, move |a, terminal, spec, cx| {
            a.place_tab(window, Tab { terminal, spec }, cx);
        })
        .detach();
    }

    /// Sessions being started right now.
    pub fn starting(&self) -> usize {
        self.starting
    }

    /// Starts from a button of the bar in `window`: in `folder` and the first account, else in
    /// the focused terminal's folder and account, or with no terminal in front in those used
    /// last, else in the Workspace root.
    pub fn start(
        &mut self,
        window: WindowId,
        launch: Launch,
        folder: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.start_in(window, launch, folder.map(|f| (f, None)), cx);
    }

    /// Like [`Self::start`], in the folder and account chosen in the start box. Finding the
    /// focused terminal's folder reads the process list, off the UI thread. A second press
    /// while the first is still starting is the same request.
    pub fn start_in(
        &mut self,
        window: WindowId,
        launch: Launch,
        chosen: Option<(PathBuf, Option<String>)>,
        cx: &mut Context<Self>,
    ) {
        let busy = match launch {
            Launch::Claude => std::mem::replace(&mut self.launching.claude_starting, true),
            Launch::Shell => self.launching.shell_starting,
        };
        if busy {
            return;
        }
        if launch == Launch::Shell
            && chosen.is_none()
            && self
                .account_in_front(window)
                .is_some_and(|id| self.account_share(&id).is_err())
        {
            self.set_notice("Could not start a shell: no such account".into(), cx);
            return;
        }
        self.starting += 1;
        cx.notify();
        let front = self
            .active_terminal(window)
            .filter(|t| self.views.contains_key(t));
        let focused = front.and_then(|t| self.service.get(t));
        let account = front.and_then(|t| self.terminal_accounts.get(&t).cloned());
        let (root, dirs) = (self.cwd.clone(), self.dirs.clone());
        cx.spawn(async move |this, cx| {
            let (folder, account) = cx
                .background_executor()
                .spawn(async move {
                    match (chosen, focused) {
                        (Some(chosen), _) => chosen,
                        (None, Some(t)) => (start_folder(t.current_folder(), &root), account),
                        (None, None) => recent_folders::load(&dirs)
                            .into_iter()
                            .find(|r| r.folder.is_dir())
                            .map_or((root, None), |r| (r.folder, r.account)),
                    }
                })
                .await;
            let _ = this.update(cx, |a, acx| a.begin(window, launch, folder, account, acx));
        })
        .detach();
    }

    fn begin(
        &mut self,
        window: WindowId,
        launch: Launch,
        folder: PathBuf,
        account: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.starting -= 1;
        let accounts = self.context.as_ref().map(|(_, s)| &s.accounts);
        let several = accounts.is_some_and(|a| !a.is_empty());
        let account = account.filter(|id| accounts.is_some_and(|a| a.iter().any(|a| a.id == *id)));
        if several {
            let used = FolderChange::Used {
                folder: folder.clone(),
                account: account.clone(),
            };
            self.change_folders(used, cx);
        }
        let (dirs, recent, used) = (self.dirs.clone(), folder.clone(), account.clone());
        cx.background_spawn(async move {
            let _ = recent_folders::record(&dirs, &recent, used.as_deref());
        })
        .detach();
        match (launch, account) {
            (Launch::Shell, None) => {
                let spec = TabSpec {
                    cwd: Some(folder),
                    ..self.default_spec()
                };
                self.open_tab(window, spec, cx);
            }
            (Launch::Shell, Some(account)) => {
                self.open_account_shell(window, folder, account, cx);
            }
            (Launch::Claude, account) => {
                let result = self
                    .context
                    .clone()
                    .ok_or("no Workspace is open".to_owned());
                let result = result.and_then(|(_, settings)| {
                    let shell = Some(self.new_shell());
                    let binding = Binding::Scratch;
                    let opts = StartOptions {
                        shell,
                        account,
                        ..StartOptions::default()
                    };
                    self.launch_session(window, &settings, binding, folder, opts, cx)
                });
                if let Err(e) = result {
                    self.launching.claude_starting = false;
                    self.set_notice(format!("Could not start Claude: {e}"), cx);
                }
            }
        }
        cx.notify();
    }

    /// A shell in a further account, so that `claude` typed in it uses that account. The
    /// account's folder is brought up to date first, off the UI thread.
    fn open_account_shell(
        &mut self,
        window: WindowId,
        folder: PathBuf,
        id: String,
        cx: &mut Context<Self>,
    ) {
        self.launching.shell_starting = true;
        let shell = self.account_shell(folder, id, cx, move |a, terminal, spec, cx| {
            a.place_tab(window, Tab { terminal, spec }, cx);
        });
        cx.spawn(async move |this, cx| {
            shell.await;
            let _ = this.update(cx, |a, acx| {
                a.launching.shell_starting = false;
                acx.notify();
            });
        })
        .detach();
    }

    fn place_tab(&mut self, window: WindowId, tab: Tab, cx: &mut Context<Self>) {
        let window = self.open_window_or_main(window);
        let terminal = tab.terminal;
        if !self.windows.add_tab(window, tab) {
            return self.forget_terminal(terminal);
        }
        self.windows.set_focused(window);
        self.after_change(cx);
    }

    fn account_shell(
        &mut self,
        folder: PathBuf,
        id: String,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, TerminalId, TabSpec, &mut Context<Self>) + 'static,
    ) -> Task<()> {
        let Ok(share) = self.account_share(&id) else {
            self.set_notice("Could not start a shell: no such account".into(), cx);
            return Task::ready(());
        };
        self.starting += 1;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let shared = cx.background_executor().spawn(async move { share() }).await;
            let _ = this.update(cx, |a, acx| {
                a.starting -= 1;
                acx.notify();
                let (own, notices) = match shared {
                    Ok(shared) => shared,
                    Err(e) => return a.set_notice(format!("Could not start a shell: {e}"), acx),
                };
                let (terminal, spec) = match a.spawn_account_shell(folder, &own, acx) {
                    Ok(shell) => shell,
                    Err(e) => {
                        return a.set_notice(format!("Could not start a terminal: {e}"), acx);
                    }
                };
                a.terminal_accounts.insert(terminal, id);
                then(a, terminal, spec, acx);
                if !notices.is_empty() {
                    a.set_notice(notices.join("; "), acx);
                }
            });
        })
    }

    pub(super) fn account_share(
        &self,
        id: &str,
    ) -> Result<impl FnOnce() -> kiln_core::Result<(PathBuf, Vec<String>)> + Send + 'static, String>
    {
        let account = self
            .context
            .as_ref()
            .and_then(|(_, s)| s.accounts.iter().find(|a| a.id == id).cloned())
            .ok_or_else(|| format!("no Claude account {id:?} in Settings"))?;
        let first = self
            .first_account()
            .ok_or("the folder of your own Claude login is unknown")?;
        let dirs = self.dirs.clone();
        Ok(move || {
            let own = accounts::folder(&dirs, &account)?;
            let notices = accounts::share::share(&first, &own)?;
            Ok((own, notices))
        })
    }

    pub(super) fn spawn_account_shell(
        &mut self,
        folder: PathBuf,
        own: &Path,
        cx: &mut Context<Self>,
    ) -> Result<(TerminalId, TabSpec), String> {
        let spec = TabSpec {
            cwd: Some(folder),
            ..self.default_spec()
        };
        let spawn = SpawnSpec {
            program: spec.program.clone(),
            args: spec.args.clone(),
            cwd: spec.cwd.clone(),
            env: vec![(
                accounts::ENV_CLAUDE_DIR.to_owned(),
                own.to_string_lossy().into_owned(),
            )],
            env_remove: accounts::LOGIN_ENV.map(str::to_owned).to_vec(),
            size: GridSize::DEFAULT,
        };
        let terminal = self.spawn_spec(spawn, cx)?;
        Ok((terminal, spec))
    }

    /// The first account's files, which the further ones share.
    pub(crate) fn first_account(&self) -> Option<accounts::First> {
        self.first_account
            .clone()
            .or_else(|| users_first(&self.dirs, self.context.as_ref().map(|c| &c.1)))
    }

    /// Stands in for the user's own Claude folder in tests.
    #[cfg(test)]
    pub(crate) fn set_first_account(&mut self, first: accounts::First) {
        self.first_account = Some(first);
    }

    /// Changes the pins or the account of a folder: here at once, in the file by the app.
    pub(crate) fn change_folders(&mut self, change: FolderChange, cx: &mut Context<Self>) {
        if let Some((_, settings)) = &mut self.context {
            change.apply(settings);
        }
        cx.emit(AreaEvent::Folders(change));
        cx.notify();
    }

    /// The colour and name of the account of a Session's terminal, once there is more than one
    /// account. The first account has no colour.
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

    /// Starts a terminal from `spec` as a new tab in `window`'s focused pane.
    pub fn open_tab(
        &mut self,
        window: WindowId,
        spec: TabSpec,
        cx: &mut Context<Self>,
    ) -> Option<TerminalId> {
        let window = self.open_window_or_main(window);
        let terminal = self.spawn_terminal(&spec, cx)?;
        if !self.windows.add_tab(window, Tab { terminal, spec }) {
            self.forget_terminal(terminal);
            return None;
        }
        self.windows.set_focused(window);
        self.after_change(cx);
        Some(terminal)
    }

    /// Starts a Session with the app's Settings: the agent command in a new tab of `window`.
    ///
    /// At `let (cwd, shell) = (self.cwd.clone(), …`: Typed into a shell, as from the bar: the
    /// terminal is still usable when Claude exits.
    pub fn start_session(
        &mut self,
        window: WindowId,
        binding: Binding,
        cx: &mut Context<Self>,
    ) -> Result<SessionId, String> {
        if let Some((_, id)) = self
            .launching
            .starting_for
            .iter()
            .find(|(b, _)| *b == binding)
        {
            return Ok(id.clone());
        }
        let (_, settings) = self.context.clone().ok_or("no Workspace is open")?;
        let (cwd, shell) = (self.cwd.clone(), Some(self.new_shell()));
        let opts = StartOptions {
            shell,
            ..StartOptions::default()
        };
        let id = self.launch_session(window, &settings, binding.clone(), cwd, opts, cx)?;
        self.launching.starting_for.push((binding, id.clone()));
        Ok(id)
    }

    /// Like [`TerminalArea::start_session`] with explicit Settings (`--smoke` swaps the agent).
    /// The ID is returned at once; the slow part (the start snapshot, `git`) runs off the UI
    /// thread and the tab opens when it is done, before the agent exists. Failures show as a
    /// notice.
    pub fn start_session_with(
        &mut self,
        window: WindowId,
        settings: &Settings,
        binding: Binding,
        cx: &mut Context<Self>,
    ) -> Result<SessionId, String> {
        let cwd = self.cwd.clone();
        self.launch_session(window, settings, binding, cwd, StartOptions::default(), cx)
    }

    /// Starts a Session in `cwd`; with a `shell`, the agent command is typed into it.
    pub(super) fn launch_session(
        &mut self,
        window: WindowId,
        settings: &Settings,
        binding: Binding,
        cwd: PathBuf,
        opts: StartOptions,
        cx: &mut Context<Self>,
    ) -> Result<SessionId, String> {
        let first_account = self.first_account.clone();
        let (ws, _) = self.context.clone().ok_or("no Workspace is open")?;
        let hook = default_hook_path().map_err(|e| e.to_string())?;
        let id = SessionId::generate();
        let (dirs, settings) = (self.dirs.clone(), settings.clone());
        let session_id = id.clone();
        let from_bar = opts.shell.is_some() && binding == Binding::Scratch;
        let started = id.clone();
        self.starting += 1;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let prepared = cx
                .background_executor()
                .spawn(async move {
                    let opts = StartOptions {
                        id: Some(session_id),
                        first_account,
                        ..opts
                    };
                    prepare_session_opts(&ws, &dirs, &settings, &hook, binding, &cwd, &opts)
                        .map_err(|e| e.to_string())
                })
                .await;
            let _ = this.update(cx, |a, acx| {
                a.starting -= 1;
                a.launching.starting_for.retain(|(_, id)| *id != started);
                if from_bar {
                    a.launching.claude_starting = false;
                }
                acx.notify();
                let result = prepared.and_then(|p| {
                    a.open_session_tab(window, &p, acx)
                        .inspect_err(|e| p.failed(e))
                        .map(|_| {
                            let mut notices = p.notices.clone();
                            if let Some(e) = &p.browser_error {
                                notices.push(format!("Session started without {e}"));
                            } else if p.browser.as_ref().is_some_and(|b| b.headed()) {
                                notices.push(
                                    "No headless browser; this Session's has a window".into(),
                                );
                            }
                            if let Some(e) = &p.kit_problem {
                                notices.push(e.clone());
                            }
                            if !notices.is_empty() {
                                a.set_notice(notices.join("; "), acx);
                            }
                        })
                });
                if let Err(e) = result {
                    a.set_notice(format!("Could not start a Session: {e}"), acx);
                }
            });
        })
        .detach();
        Ok(id)
    }

    fn open_session_tab(
        &mut self,
        window: WindowId,
        prepared: &PreparedSession,
        cx: &mut Context<Self>,
    ) -> Result<TerminalId, String> {
        let window = self.open_window_or_main(window);
        let (terminal, spec) = self.spawn_session(prepared, cx)?;
        if !self.windows.add_tab(window, Tab { terminal, spec }) {
            self.forget_terminal(terminal);
            return Err("could not add the tab".into());
        }
        self.windows.set_focused(window);
        self.after_change(cx);
        Ok(terminal)
    }

    /// The terminal of a Session, not yet in any window.
    pub(super) fn spawn_session(
        &mut self,
        prepared: &PreparedSession,
        cx: &mut Context<Self>,
    ) -> Result<(TerminalId, TabSpec), String> {
        let terminal = self.spawn_spec(prepared.spawn.clone(), cx)?;
        let spec = TabSpec {
            title: prepared.title.clone(),
            program: None,
            args: Vec::new(),
            cwd: prepared.spawn.cwd.clone(),
            doc: None,
            diff: None,
            file: None,
            graph: None,
        };
        self.session_labels.insert(terminal, prepared.title.clone());
        self.restore.agents.insert(
            terminal,
            (prepared.id.to_string(), prepared.binding.clone()),
        );
        if let Some(handle) = self.service.get(terminal) {
            prepared.attached(&handle);
        }
        if self
            .context
            .as_ref()
            .is_some_and(|(_, s)| !s.accounts.is_empty())
            && let Some(account) = account_of(&self.dirs, &prepared.id)
        {
            self.terminal_accounts.insert(terminal, account);
        }
        if !prepared.notices.is_empty() {
            self.set_notice(prepared.notices.join("; "), cx);
        }
        if let Some(browser) = &prepared.browser {
            let watch = self.watch_pages(terminal, browser.cdp_endpoint(), cx);
            let capture = self.context.as_ref().map(|(_, s)| {
                let (session, days) = (prepared.id.to_string(), s.snapshot_prune_days());
                let end = browser.cdp_endpoint();
                crate::page_shots_view::capture(end, &self.dirs, &session, days, cx)
            });
            let link = BrowserLink {
                endpoint: browser.cdp_endpoint(),
                browser: Some(Arc::downgrade(browser)),
                headed: browser.headed(),
                content: false,
                _watch: Some(watch),
                _capture: capture,
            };
            self.browsers.insert(terminal, link);
        }
        Ok((terminal, spec))
    }

    /// Splits the focused pane with a new shell, started like any other: in the focused
    /// terminal's folder.
    ///
    /// At `if layout.terminal_ids().is_empty()`: Nothing to split yet: the new shell fills the
    /// empty pane.
    ///
    /// At `let pane = if l.pane(pane).is_some()`: The pane may have closed while the folder was
    /// looked up.
    pub fn split(&mut self, window: WindowId, axis: Axis, cx: &mut Context<Self>) {
        let Some(layout) = self.windows.layout(window) else {
            return;
        };
        if layout.terminal_ids().is_empty() {
            return self.new_tab(window, cx);
        }
        let pane = layout.focus();
        let account = self.account_in_front(window);
        self.in_current_folder(window, cx, move |a, folder, cx| {
            let Some(account) = account else {
                let spec = TabSpec {
                    cwd: Some(folder),
                    ..a.default_spec()
                };
                let Some(terminal) = a.spawn_terminal(&spec, cx) else {
                    return;
                };
                return a.place_split(window, pane, axis, Tab { terminal, spec }, cx);
            };
            a.account_shell(folder, account, cx, move |a, terminal, spec, cx| {
                a.place_split(window, pane, axis, Tab { terminal, spec }, cx);
            })
            .detach();
        });
    }

    fn account_in_front(&self, window: WindowId) -> Option<String> {
        let front = self.active_terminal(window)?;
        self.terminal_accounts.get(&front).cloned()
    }

    fn place_split(
        &mut self,
        window: WindowId,
        pane: PaneId,
        axis: Axis,
        tab: Tab,
        cx: &mut Context<Self>,
    ) {
        let terminal = tab.terminal;
        let split = self.windows.layout_mut(window).and_then(|l| {
            let pane = if l.pane(pane).is_some() {
                pane
            } else {
                l.focus()
            };
            l.split(pane, axis, tab)
        });
        if split.is_none() {
            self.forget_terminal(terminal);
        }
        self.windows.set_focused(window);
        self.after_change(cx);
    }

    /// Runs `then` with the folder a new terminal of `window` starts in: the focused terminal's
    /// current folder, else the Workspace root. Finding it reads the process list, off the UI
    /// thread.
    fn in_current_folder(
        &mut self,
        window: WindowId,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, PathBuf, &mut Context<Self>) + 'static,
    ) {
        let focused = self
            .active_terminal(window)
            .and_then(|t| self.service.get(t));
        let root = self.cwd.clone();
        cx.spawn(async move |this, cx| {
            let folder = cx
                .background_executor()
                .spawn(async move { start_folder(focused.and_then(|t| t.current_folder()), &root) })
                .await;
            let _ = this.update(cx, |a, acx| then(a, folder, acx));
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shell_command_is_a_program_and_its_arguments() {
        assert_eq!(shell_spec("  "), None);
        let spec = shell_spec("pwsh").expect("a shell");
        assert_eq!(
            (spec.program.as_str(), spec.args),
            ("pwsh", vec!["-NoLogo".to_owned()])
        );
        let spec = shell_spec("\"/opt/my tools/zsh\" -i").expect("a shell");
        assert_eq!(spec.program, "/opt/my tools/zsh");
        assert_eq!(spec.args, ["-i"]);
    }

    #[test]
    fn a_shell_that_is_not_there_is_named() {
        assert_eq!(missing_shell(""), None);
        let why = missing_shell("no-such-shell-here").expect("missing");
        assert!(why.contains("no-such-shell-here"), "{why}");
        for name in found_shells() {
            assert_eq!(missing_shell(name), None, "{name}");
        }
    }
}
