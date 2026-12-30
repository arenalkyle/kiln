//! Saving what is open to `restore.json` and bringing the last run's terminals back on request
//! (ADR-0017). Saves and the other writes to the record run one at a time, in the order asked.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui::Context;
use kiln_core::Dirs;
use kiln_core::layout::{Node, PaneId, Tab, TabSpec};
use kiln_core::restore::{
    CacheState, Item, Offer, Place, RestoreStore, SavedTab, SavedWindow, Start, Step, TabKind,
    WindowKind, conversation, plan, saved_tree,
};
use kiln_core::session::{
    Binding, PreparedSession, SessionId, StartOptions, account_of, default_hook_path,
    prepare_session_opts,
};
use kiln_core::terminal::TerminalId;
use kiln_core::time::OffsetDateTime;
use kiln_core::windows::MAIN_WINDOW;

use super::TerminalArea;
use crate::writes::{QUIT_LIMIT, Writes};

const SAVE_EVERY: Duration = Duration::from_secs(1);

pub(super) struct Restoring {
    store: RestoreStore,
    writes: Writes,
    /// Makes each write its own, as [`Writes`] drops repeats.
    ops: u64,
    saved: Option<Vec<SavedWindow>>,
    saving: bool,
    dirty: bool,
    /// Set at quit: the layout emptied by closing every terminal is never saved.
    quitting: bool,
    /// The Session and start binding of every Session terminal.
    pub(super) agents: HashMap<TerminalId, (String, Binding)>,
    /// Terminals Kiln runs for itself (a reviewer), which are not the user's to restore.
    pub(super) background: HashSet<TerminalId>,
    offer: Option<Arc<Offer>>,
    progress: Option<(usize, usize)>,
}

impl Restoring {
    pub(super) fn new(store: RestoreStore) -> Self {
        Self {
            store,
            writes: Writes::default(),
            ops: 0,
            saved: None,
            saving: false,
            dirty: false,
            quitting: false,
            agents: HashMap::new(),
            background: HashSet::new(),
            offer: None,
            progress: None,
        }
    }
}

type Share = Box<dyn FnOnce() -> Result<(PathBuf, Vec<String>), String> + Send>;

/// One terminal to bring back.
enum Job {
    Shell(PathBuf),
    AccountShell {
        folder: PathBuf,
        id: String,
        share: Share,
    },
    Claude(Box<dyn FnOnce() -> Result<PreparedSession, String> + Send>),
}

enum Ready {
    Shell(PathBuf),
    AccountShell {
        folder: PathBuf,
        id: String,
        own: PathBuf,
        notices: Vec<String>,
    },
    Claude(Box<PreparedSession>),
}

impl TerminalArea {
    /// The last run's terminals, while they are on offer.
    pub fn restore_offer(&self) -> Option<&Arc<Offer>> {
        self.restore.offer.as_ref()
    }

    /// `(current, total)` while a restore runs.
    pub fn restore_progress(&self) -> Option<(usize, usize)> {
        self.restore.progress
    }

    /// Takes over the record and looks for what to offer. Call once, before any save.
    pub(super) fn restore_start(&mut self, cx: &mut Context<Self>) {
        let Some(turn) = self.restore.writes.begin("restore", "start") else {
            return;
        };
        let id = turn.id;
        let (store, dirs) = (self.restore.store.clone(), self.dirs.clone());
        cx.spawn(async move |this, cx| {
            let started = cx
                .background_executor()
                .spawn(turn.run(move || store.start(OffsetDateTime::now_utc())))
                .await;
            let file = this.update(cx, |a, acx| {
                a.restore.writes.finish(id);
                match started {
                    Ok(Start::Owned(file)) => file,
                    Ok(Start::Held) => None,
                    Err(e) => {
                        a.set_notice(format!("Could not read the last Sessions: {e}"), acx);
                        None
                    }
                }
            });
            let Ok(Some(file)) = file else { return };
            let offer = cx
                .background_executor()
                .spawn(async move {
                    Offer::build(&dirs, file, &HashSet::new(), OffsetDateTime::now_utc())
                })
                .await;
            let _ = this.update(cx, |a, acx| {
                a.restore.offer = Some(Arc::new(offer));
                acx.notify();
            });
        })
        .detach();
    }

    fn saved_windows(&self) -> Vec<SavedWindow> {
        self.windows
            .ids()
            .into_iter()
            .filter_map(|id| {
                let root = self.windows.layout(id)?.root();
                let tree = saved_tree(root, &|tab| self.saved_tab(tab))?;
                let kind = if id == MAIN_WINDOW {
                    WindowKind::Main
                } else {
                    WindowKind::Detached
                };
                Some(SavedWindow { kind, tree })
            })
            .collect()
    }

    fn saved_tab(&self, tab: &Tab) -> Option<SavedTab> {
        let id = tab.terminal;
        if !self.views.contains_key(&id) || self.restore.background.contains(&id) {
            return None;
        }
        let started_in = || tab.spec.cwd.clone().unwrap_or_else(|| self.cwd.clone());
        Some(match self.restore.agents.get(&id) {
            Some((session, binding)) => SavedTab {
                kind: TabKind::Claude,
                cwd: started_in(),
                session: Some(session.clone()),
                binding: Some(
                    self.sessions
                        .iter()
                        .find(|s| &s.id == session)
                        .map_or_else(|| binding.clone(), |s| s.binding.clone()),
                ),
                number: self.numbers.get(id),
                account: None,
            },
            None => SavedTab {
                kind: TabKind::Shell,
                cwd: self
                    .headers
                    .get(&id)
                    .and_then(|h| h.folder.clone())
                    .unwrap_or_else(started_in),
                session: None,
                binding: None,
                number: self.numbers.get(id),
                account: self.terminal_accounts.get(&id).cloned(),
            },
        })
    }

    /// Something that is saved may have changed: writes it off the UI thread, at most once per
    /// [`SAVE_EVERY`].
    pub(super) fn restore_changed(&mut self, cx: &mut Context<Self>) {
        self.restore.dirty = true;
        if std::mem::replace(&mut self.restore.saving, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(Some((turn, windows))) = this.update(cx, |a, _| a.restore_next_save())
                else {
                    break;
                };
                let (id, store) = (turn.id, this.update(cx, |a, _| a.restore.store.clone()));
                let Ok(store) = store else { break };
                let saved = cx
                    .background_executor()
                    .spawn(turn.run(move || store.save(windows, OffsetDateTime::now_utc())))
                    .await;
                let done = this.update(cx, |a, acx| {
                    a.restore.writes.finish(id);
                    if let Err(e) = saved {
                        a.restore.saved = None;
                        a.set_notice(format!("Could not save the open terminals: {e}"), acx);
                    }
                });
                if done.is_err() {
                    break;
                }
                cx.background_executor().timer(SAVE_EVERY).await;
            }
        })
        .detach();
    }

    /// `None` ends the saving task: there is nothing new to write.
    ///
    /// At `let due = std::mem::take(&mut self.restore.dirty)`: A half-restored layout is not saved:
    /// the record stays whole until the restore ends.
    fn restore_next_save(&mut self) -> Option<(crate::writes::Turn, Vec<SavedWindow>)> {
        let due = std::mem::take(&mut self.restore.dirty)
            && !self.restore.quitting
            && self.restore.progress.is_none();
        let windows = due.then(|| self.saved_windows());
        let windows = windows.filter(|w| self.restore.saved.as_ref() != Some(w));
        let next = windows.and_then(|windows| {
            self.restore.ops += 1;
            let op = self.restore.ops.to_string();
            let turn = self.restore.writes.begin("restore", &op)?;
            self.restore.saved = Some(windows.clone());
            Some((turn, windows))
        });
        self.restore.saving = next.is_some();
        next
    }

    /// The last save, before the terminals are closed. Later changes are not saved.
    pub(crate) fn restore_quit(&mut self) {
        if std::mem::replace(&mut self.restore.quitting, true) {
            return;
        }
        self.restore.writes.drain(QUIT_LIMIT);
        if self.restore.progress.is_some() {
            return;
        }
        let windows = self.saved_windows();
        if let Err(e) = self.restore.store.save(windows, OffsetDateTime::now_utc()) {
            eprintln!("kiln: could not save the open terminals: {e}");
        }
    }

    /// Ends the offer for good.
    pub fn restore_dismiss(&mut self, cx: &mut Context<Self>) {
        self.restore.offer = None;
        cx.notify();
        self.restore.ops += 1;
        let op = self.restore.ops.to_string();
        let Some(turn) = self.restore.writes.begin("restore", &op) else {
            return;
        };
        let (id, store) = (turn.id, self.restore.store.clone());
        cx.spawn(async move |this, cx| {
            let dropped = cx
                .background_executor()
                .spawn(turn.run(move || store.dismiss()))
                .await;
            let _ = this.update(cx, |a, acx| {
                a.restore.writes.finish(id);
                if let Err(e) = dropped {
                    a.set_notice(format!("Could not drop the last Sessions: {e}"), acx);
                }
            });
        })
        .detach();
    }

    /// Brings back the `chosen` items of the offer, one after another. Windows and splits come
    /// back when the main window has no terminal yet; else all become tabs of its focused pane.
    /// The offer is looked at again first: when what it says of a chosen item no longer holds,
    /// it is shown anew and nothing starts. The record is dropped only when the restore ends.
    pub fn restore_run(&mut self, chosen: &BTreeSet<usize>, cx: &mut Context<Self>) {
        let Some(offer) = self.restore.offer.clone() else {
            return;
        };
        let steps = plan(&offer, chosen).len();
        if steps == 0 {
            return;
        }
        self.restore.offer = None;
        self.restore.progress = Some((1, steps));
        cx.notify();
        let dirs = self.dirs.clone();
        let sessions: Vec<String> = self.restore.agents.values().map(|a| a.0.clone()).collect();
        let chosen = chosen.clone();
        cx.spawn(async move |this, cx| {
            let shown = offer.clone();
            let picked = chosen.clone();
            let (fresh, claude) = cx
                .background_executor()
                .spawn(async move {
                    let open = sessions
                        .iter()
                        .filter_map(|s| conversation(&dirs, s).id)
                        .collect();
                    let file = shown.file.clone();
                    let claude = claude_among(&dirs, &shown, &picked);
                    let fresh = Offer::build(&dirs, file, &open, OffsetDateTime::now_utc());
                    (fresh, claude)
                })
                .await;
            let _ = this.update(cx, |a, acx| {
                a.restore_steps(&offer, fresh, claude, &chosen, acx);
            });
        })
        .detach();
    }

    fn restore_steps(
        &mut self,
        shown: &Offer,
        offer: Offer,
        claude: Option<bool>,
        chosen: &BTreeSet<usize>,
        cx: &mut Context<Self>,
    ) {
        if chosen
            .iter()
            .any(|i| changed(&shown.items[*i], &offer.items[*i]))
        {
            self.restore.progress = None;
            self.restore.offer = Some(Arc::new(offer));
            self.set_notice("The offer has changed: look again".into(), cx);
            return;
        }
        if let Some(first_only) = claude {
            let again = chosen.clone();
            if self.hold_for_account(first_only, None, cx, move |a, cx| a.restore_run(&again, cx)) {
                self.restore.progress = None;
                self.restore.offer = Some(Arc::new(offer));
                return;
            }
        }
        let steps = plan(&offer, chosen);
        let full = !self
            .windows
            .layout(MAIN_WINDOW)
            .is_some_and(|l| l.terminal_ids().iter().any(|t| self.views.contains_key(t)));
        cx.spawn(async move |this, cx| {
            let mut placed = HashMap::new();
            let mut failed = Vec::new();
            let mut left = BTreeSet::new();
            for (n, step) in steps.iter().enumerate() {
                let item = &offer.items[step.item];
                let Ok(job) = this.update(cx, |a, acx| {
                    a.restore.progress = Some((n + 1, steps.len()));
                    acx.notify();
                    let tabs = offer.file.tabs();
                    a.restore_job(item, tabs[step.item])
                }) else {
                    return;
                };
                let ready = match job {
                    Ok(Job::Claude(prepare)) => cx
                        .background_executor()
                        .spawn(async move { prepare() })
                        .await
                        .map(|p| Ready::Claude(Box::new(p))),
                    Ok(Job::AccountShell { folder, id, share }) => cx
                        .background_executor()
                        .spawn(async move { share() })
                        .await
                        .map(|(own, notices)| Ready::AccountShell {
                            folder,
                            id,
                            own,
                            notices,
                        }),
                    Ok(Job::Shell(folder)) => Ok(Ready::Shell(folder)),
                    Err(e) => Err(e),
                };
                let Ok(()) = this.update(cx, |a, acx| {
                    let terminal = ready.and_then(|r| match r {
                        Ready::Claude(p) => a.spawn_session(&p, acx).inspect_err(|e| p.failed(e)),
                        Ready::Shell(folder) => a.restore_shell(folder, acx),
                        Ready::AccountShell {
                            folder,
                            id,
                            own,
                            notices,
                        } => a.restore_account_shell(folder, id, &own, notices, acx),
                    });
                    match terminal {
                        Ok((id, spec)) => {
                            a.restore_place(step, Tab { terminal: id, spec }, full, &placed);
                            placed.insert(step.item, id);
                            let old = offer.file.tabs()[step.item].session.clone();
                            let new = a.restore.agents.get(&id).map(|(s, _)| s.clone());
                            if let Some((old, new)) = old.zip(new) {
                                a.relink_ghost(&old, &new, acx);
                            }
                            a.after_change(acx);
                        }
                        Err(e) => {
                            left.insert(step.item);
                            failed.push(format!("{}: {e}", item.cwd.display()));
                        }
                    }
                }) else {
                    return;
                };
            }
            let rest = offer.only(&left);
            let _ = this.update(cx, |a, acx| {
                a.restore_finish(&steps, &offer.items, full, &placed, failed, acx);
                a.restore_settle(rest, acx);
            });
        })
        .detach();
    }

    /// Saves what is open now, then makes `rest` (what failed) the record and the offer: in
    /// that order, so that a crash in between loses nothing.
    fn restore_settle(&mut self, rest: Offer, cx: &mut Context<Self>) {
        let record = rest.file.clone();
        self.restore.offer = (!rest.items.is_empty()).then(|| Arc::new(rest));
        cx.notify();
        self.restore.ops += 1;
        let op = self.restore.ops.to_string();
        let Some(turn) = self.restore.writes.begin("restore", &op) else {
            return;
        };
        let windows = self.saved_windows();
        self.restore.saved = Some(windows.clone());
        let (id, store) = (turn.id, self.restore.store.clone());
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(turn.run(move || {
                    store.save(windows, OffsetDateTime::now_utc())?;
                    store.keep(&record)
                }))
                .await;
            let _ = this.update(cx, |a, acx| {
                a.restore.writes.finish(id);
                if let Err(e) = done {
                    a.restore.saved = None;
                    a.set_notice(format!("Could not save the open terminals: {e}"), acx);
                }
            });
        })
        .detach();
    }

    fn restore_job(&mut self, item: &Item, tab: &SavedTab) -> Result<Job, String> {
        if item.kind == TabKind::Shell {
            let folder = item.cwd.clone();
            let Some(id) = tab.account.clone() else {
                return Ok(Job::Shell(folder));
            };
            let share = self.account_share(&id)?;
            return Ok(Job::AccountShell {
                folder,
                id,
                share: Box::new(move || share().map_err(|e| e.to_string())),
            });
        }
        let session = tab.session.clone();
        let (ws, settings) = self.context.clone().ok_or("no Workspace is open")?;
        let hook = default_hook_path().map_err(|e| e.to_string())?;
        let dirs = self.dirs.clone();
        let binding = item.binding.clone().unwrap_or(Binding::Scratch);
        let cwd = item.cwd.clone();
        let mut opts = StartOptions {
            id: Some(SessionId::generate()),
            shell: Some(self.new_shell()),
            resume: item.conversation.clone(),
            first_account: self.first_account.clone(),
            ..StartOptions::default()
        };
        Ok(Job::Claude(Box::new(move || {
            opts.account = session
                .and_then(|s| SessionId::parse(&s).ok())
                .and_then(|id| account_of(&dirs, &id));
            prepare_session_opts(&ws, &dirs, &settings, &hook, binding, &cwd, &opts)
                .map_err(|e| e.to_string())
        })))
    }

    fn restore_account_shell(
        &mut self,
        folder: PathBuf,
        id: String,
        own: &Path,
        notices: Vec<String>,
        cx: &mut Context<Self>,
    ) -> Result<(TerminalId, TabSpec), String> {
        if !folder.is_dir() {
            return Err("the folder is gone".into());
        }
        let (terminal, spec) = self.spawn_account_shell(folder, own, cx)?;
        self.terminal_accounts.insert(terminal, id);
        if !notices.is_empty() {
            self.set_notice(notices.join("; "), cx);
        }
        Ok((terminal, spec))
    }

    fn restore_shell(
        &mut self,
        folder: PathBuf,
        cx: &mut Context<Self>,
    ) -> Result<(TerminalId, TabSpec), String> {
        if !folder.is_dir() {
            return Err("the folder is gone".into());
        }
        let spec = TabSpec {
            cwd: Some(folder),
            ..self.default_spec()
        };
        let id = self
            .spawn_terminal(&spec, cx)
            .ok_or("could not start a shell")?;
        Ok((id, spec))
    }

    fn restore_place(
        &mut self,
        step: &Step,
        tab: Tab,
        full: bool,
        placed: &HashMap<usize, TerminalId>,
    ) {
        let terminal = tab.terminal;
        let at = |item: usize| placed.get(&item).and_then(|t| self.windows.pane_of(*t));
        let done = full
            && match step.place {
                Place::First => {
                    let added = self.windows.add_tab(MAIN_WINDOW, tab.clone());
                    if added && step.window > 0 {
                        self.windows.detach(terminal);
                    }
                    added
                }
                Place::SplitOf {
                    item,
                    axis,
                    ratio,
                    before,
                } => at(item).is_some_and(|(window, pane)| {
                    let Some(layout) = self.windows.layout_mut(window) else {
                        return false;
                    };
                    let Some(new) = layout.split_at(pane, axis, tab.clone(), before) else {
                        return false;
                    };
                    if let Some(path) = split_path(layout.root(), new) {
                        layout.set_ratio(&path, ratio);
                    }
                    true
                }),
                Place::TabOf { item } => at(item).is_some_and(|(window, pane)| {
                    self.windows
                        .layout_mut(window)
                        .is_some_and(|l| l.add_tab(pane, tab.clone()))
                }),
            };
        if !done {
            self.windows.add_tab(MAIN_WINDOW, tab);
        }
    }

    fn restore_finish(
        &mut self,
        steps: &[Step],
        items: &[Item],
        full: bool,
        placed: &HashMap<usize, TerminalId>,
        failed: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        self.restore.progress = None;
        let mut saved_order: Vec<_> = placed.iter().collect();
        saved_order.sort();
        let terminals: Vec<(TerminalId, Option<u32>)> = saved_order
            .iter()
            .map(|(item, t)| (**t, items[**item].number))
            .collect();
        self.numbers.restore(&terminals);
        if full {
            for step in steps.iter().filter(|s| s.active) {
                let Some(t) = placed.get(&step.item) else {
                    continue;
                };
                if let Some(w) = self.windows.window_of(*t)
                    && let Some(l) = self.windows.layout_mut(w)
                {
                    l.activate(*t);
                }
            }
            let first = steps.first().and_then(|s| placed.get(&s.item));
            if let Some((w, pane)) = first.and_then(|t| self.windows.pane_of(*t))
                && let Some(l) = self.windows.layout_mut(w)
            {
                l.set_focus(pane);
            }
            self.windows.set_focused(MAIN_WINDOW);
        }
        if !failed.is_empty() {
            self.notice = Some(format!("Could not restore {}", failed.join("; ")));
        }
        self.after_change(cx);
    }
}

/// Of the `chosen` items that start Claude, whether one resumes a conversation of the first
/// account; `None` when none starts it.
fn claude_among(dirs: &Dirs, offer: &Offer, chosen: &BTreeSet<usize>) -> Option<bool> {
    let tabs = offer.file.tabs();
    let claude: Vec<usize> = chosen
        .iter()
        .copied()
        .filter(|i| offer.items[*i].kind != TabKind::Shell)
        .collect();
    let first = claude.iter().any(|i| {
        let session = tabs[*i]
            .session
            .as_deref()
            .and_then(|s| SessionId::parse(s).ok());
        offer.items[*i].conversation.is_some()
            && session.and_then(|id| account_of(dirs, &id)).is_none()
    });
    (!claude.is_empty()).then_some(first)
}

/// Whether what was shown of an item, and so what a click on it costs or does, no longer holds.
fn changed(shown: &Item, now: &Item) -> bool {
    let warm = |i: &Item| matches!(i.cache, Some(CacheState::Warm { .. }));
    shown.blocked != now.blocked || shown.tokens != now.tokens || warm(shown) != warm(now)
}

/// The path of the split that `pane` is a side of, for [`kiln_core::layout::Layout::set_ratio`].
fn split_path(node: &Node, pane: PaneId) -> Option<Vec<bool>> {
    let Node::Split(s) = node else { return None };
    for (second, child) in [(false, &s.first), (true, &s.second)] {
        if matches!(&**child, Node::Pane(p) if p.id == pane) {
            return Some(Vec::new());
        }
        if let Some(mut path) = split_path(child, pane) {
            path.insert(0, second);
            return Some(path);
        }
    }
    None
}
