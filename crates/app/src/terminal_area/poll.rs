//! The background poll: Sessions, usage, headers and processes.

use kiln_core::accounts::{AccountName, Profile};

use super::*;

/// Every open card of the Workspace `key` and its latest [`RESOLVED_KEPT`] resolved ones, oldest
/// first.
fn recent_cards(store: &CardStore, key: &str) -> kiln_core::Result<Vec<Card>> {
    let mut mine: Vec<Card> = store
        .load()?
        .cards
        .into_iter()
        .filter(|c| c.workspace == key)
        .collect();
    let resolved = mine.iter().filter(|c| !c.is_open()).count();
    let mut drop = resolved.saturating_sub(RESOLVED_KEPT);
    mine.retain(|c| {
        if c.is_open() || drop == 0 {
            return true;
        }
        drop -= 1;
        false
    });
    Ok(mine)
}

/// Session logs and transcripts as read so far (see [`kiln_core::attention`], [`kiln_core::usage`]).
#[derive(Default)]
pub(super) struct TickerState {
    attention: AttentionCache,
    digests: DigestCache,
    /// Loaded from `usage.json` by the first poll.
    usage: Option<UsageStore>,
    unsaved: bool,
    /// The Workspace's lasting usage records (ADR-0018).
    records: UsageCounter,
    saved_at: Option<Instant>,
    profiles: HashMap<PathBuf, (Stamp, Profile)>,
}

type Stamp = (Option<std::time::SystemTime>, u64);

/// `usage.json` is written at most this often (and when Kiln quits).
const USAGE_SAVE_EVERY: std::time::Duration = std::time::Duration::from_secs(30);

fn lock(state: &Mutex<TickerState>) -> MutexGuard<'_, TickerState> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}

impl TickerState {
    /// Reads the new log lines and transcript lines of the recent Sessions and returns what the
    /// Ticker needs: each Session's state and the usage totals.
    ///
    /// At `let _ = store.save(&dirs.usage_file());`: A cache: failing to write it only costs a
    /// re-read at the next start.
    fn update(
        &mut self,
        ws: &Workspace,
        dirs: &Dirs,
        sessions: &[SessionRecord],
        now: OffsetDateTime,
    ) -> (HashMap<String, SessionAttention>, UsageReport) {
        self.attention.refresh(dirs, sessions, now);
        let states = self.attention.states();
        let store = self.usage.get_or_insert_with(|| UsageStore::open(dirs));
        self.unsaved |= store.refresh_all(&states);
        self.unsaved |= store.refresh_reported(&dirs.statusline_dir(), now);
        store.prune(now);
        self.records
            .record_due(ws, dirs, sessions, std::process::id(), now);
        let due = self
            .saved_at
            .is_none_or(|at| at.elapsed() >= USAGE_SAVE_EVERY);
        if self.unsaved && due {
            let _ = store.save(&dirs.usage_file());
            self.unsaved = false;
            self.saved_at = Some(Instant::now());
        }
        (states, store.report(now))
    }

    /// The digest of each of `sessions` (ID and repository root) from its event log.
    ///
    /// At `for (id, root) in sessions`: A collision shows only against cached Sessions, so all are
    /// read before any digest.
    fn digests(
        &mut self,
        dirs: &Dirs,
        sessions: &[(String, String)],
        entries: &[CheckEntry],
    ) -> HashMap<String, Digest> {
        self.digests
            .retain(|id| sessions.iter().any(|(s, _)| s == id));
        let log = |id: &str| dirs.events_dir().join(format!("{id}.jsonl"));
        for (id, root) in sessions {
            let _ = self.digests.refreshed(id, &log(id), root, entries);
        }
        sessions
            .iter()
            .filter_map(|(id, root)| {
                let tracker = self.digests.refreshed(id, &log(id), root, entries).ok()?;
                Some((id.clone(), tracker.digest()))
            })
            .collect()
    }

    /// What the usage lines on screen show (ADR-0018).
    fn totals(
        &mut self,
        ws: &Workspace,
        dirs: &Dirs,
        sessions: &[SessionRecord],
        wanted: Vec<Subject>,
    ) -> Usage {
        wanted
            .into_iter()
            .map(|subject| {
                let total = match &subject {
                    Subject::Ticket(id) => self.records.ticket_total(ws, dirs, sessions, id),
                    Subject::Session(id) => {
                        let known = self.records.session_total(ws, dirs, sessions, id);
                        TicketTotal {
                            sessions: 1,
                            unrecorded: usize::from(known.is_none()),
                            models: known.unwrap_or_default(),
                        }
                    }
                };
                (subject, total)
            })
            .collect()
    }

    fn profiles(
        &mut self,
        dirs: &Dirs,
        first: Option<&accounts::First>,
        settings: &Settings,
    ) -> HashMap<Option<String>, Profile> {
        std::iter::once(None)
            .chain(settings.accounts.iter().map(|a| Some(a.id.clone())))
            .map(|id| {
                let file = accounts::claude_json(dirs, first, settings, id.as_deref());
                let profile = file.map(|f| self.profile(f)).unwrap_or_default();
                (id, profile)
            })
            .collect()
    }

    fn profile(&mut self, file: PathBuf) -> Profile {
        let Ok(meta) = std::fs::metadata(&file) else {
            return Profile::default();
        };
        let stamp = (meta.modified().ok(), meta.len());
        match self.profiles.get(&file) {
            Some((read, profile)) if *read == stamp => profile.clone(),
            _ => {
                let profile = accounts::read_profile(&file);
                self.profiles.insert(file, (stamp, profile.clone()));
                profile
            }
        }
    }

    fn save(&mut self, dirs: &Dirs) {
        if let (true, Some(store)) = (self.unsaved, &self.usage) {
            let _ = store.save(&dirs.usage_file());
            self.unsaved = false;
        }
    }
}

/// How often Session events are read.
pub(super) const POLL_EVERY: std::time::Duration = std::time::Duration::from_secs(2);

/// What one poll needs, copied out of the hub so it can run on a background thread.
pub(super) struct PollJob {
    ws: Workspace,
    dirs: Dirs,
    settings: Settings,
    live: HashSet<u64>,
    /// Prune snapshots of Sessions older than this many days first (once per start).
    prune_days: Option<u32>,
    ticker: Arc<Mutex<TickerState>>,
    /// The usage lines on screen.
    wanted: Vec<Subject>,
    processes: ProcessJob,
    first: Option<accounts::First>,
    /// Card writes finished when the job was built, so before it reads the cards.
    card_writes_done: u64,
}

/// What one reading of the processes needs.
struct ProcessJob {
    watch: Arc<Mutex<processes_panel::Watch>>,
    agent_command: String,
    ports: bool,
    service: TerminalService,
}

impl ProcessJob {
    fn run(self) -> processes_panel::Scan {
        processes_panel::scan(&self.watch, &self.agent_command, self.ports, &self.service)
    }
}

pub(super) struct PollResult {
    cards: Vec<Card>,
    card_writes_done: u64,
    sessions: Vec<SessionRecord>,
    tickets_changed: bool,
    /// Tab titles by terminal number, for the Sessions of this process.
    labels: HashMap<u64, String>,
    titles: HashMap<String, String>,
    plans: HashMap<TerminalId, Plan>,
    attention: HashMap<String, SessionAttention>,
    usage: UsageReport,
    totals: Usage,
    digests: HashMap<String, Digest>,
    deliveries: Vec<Delivery>,
    processes: processes_panel::Scan,
    profiles: HashMap<Option<String>, Profile>,
}

impl PollJob {
    /// At `let now = OffsetDateTime::now_utc();`: Not those that can have a card.
    pub(super) fn run(self) -> Option<PollResult> {
        let mut index = Index::open(&self.ws, &self.dirs).ok()?;
        let tickets_changed = index.sync().ok()?.changed();
        if let Some(days) = self.prune_days {
            let _ = index.sync_sessions(&self.dirs, &self.settings.external_prefixes);
            let age = std::time::Duration::from_secs(u64::from(days) * 86_400);
            let _ = index.prune_snapshots(age);
        }
        let opts = SyncOptions {
            live_terminals: Some(self.live),
            ..SyncOptions::default()
        };
        index
            .sync_sessions_and_cards(&self.dirs, &self.settings.external_prefixes, &opts)
            .ok()?;
        let own = std::process::id();
        let sessions = index.sessions().ok()?;
        if let Some(days) = self.prune_days {
            let now = OffsetDateTime::now_utc();
            let carded: Vec<&str> = sessions
                .iter()
                .filter(|s| crate::live_card::may_have_card(s, now))
                .map(|s| s.id.as_str())
                .collect();
            let age = std::time::Duration::from_secs(u64::from(days) * 86_400);
            let root = self.dirs.page_shots_root();
            kiln_core::page_shots::prune(&root, age, std::time::SystemTime::now(), &carded);
        }
        let (attention, usage) =
            lock(&self.ticker).update(&self.ws, &self.dirs, &sessions, OffsetDateTime::now_utc());
        let labels = sessions
            .iter()
            .filter(|s| s.pid.is_none_or(|p| p == own))
            .filter_map(|s| {
                let binding = chips::shown_binding(&s.binding, self.settings.tickets_enabled);
                Some((s.terminal?, binding.label()))
            })
            .collect();
        let key = workspace_key_of(&self.ws);
        let store = CardStore::new(self.dirs.cards_file());
        if let Err(e) =
            kiln_core::result_page::tree_pages(&store, &self.ws, self.settings.tree_pages)
        {
            eprintln!("kiln: cannot write a tree page: {e}");
        }
        let cards = recent_cards(&store, &key).ok()?;
        let running: Vec<&SessionRecord> = sessions
            .iter()
            .filter(|s| s.workspace == key && s.state != SessionState::Ended)
            .filter(|s| s.pid.is_none_or(|p| p == own))
            .collect();
        let mut titles = HashMap::new();
        for s in &running {
            let title = match &chips::shown_binding(&s.binding, self.settings.tickets_enabled) {
                Binding::Ticket(id) => index.resolve(id).ok().map(|t| t.title),
                Binding::External { id, .. } => {
                    index.external(id).ok().flatten().and_then(|e| e.title)
                }
                Binding::Scratch => None,
            };
            if let (Some(id), Some(title)) = (s.binding.id(), title) {
                titles.insert(title_key(id), title);
            }
        }
        let plans = running
            .iter()
            .filter_map(|s| {
                let binding = chips::shown_binding(&s.binding, self.settings.tickets_enabled);
                let plan = plan_for(&index, &binding).ok().flatten()?;
                Some((TerminalId(s.terminal?), plan))
            })
            .collect();
        let roots: Vec<(String, String)> = running
            .iter()
            .map(|s| (s.id.clone(), context_for(&index, s).root))
            .collect();
        let digests = lock(&self.ticker).digests(&self.dirs, &roots, &self.ws.checks().0);
        let totals = lock(&self.ticker).totals(&self.ws, &self.dirs, &sessions, self.wanted);
        let profiles = lock(&self.ticker).profiles(&self.dirs, self.first.as_ref(), &self.settings);
        Some(PollResult {
            profiles,
            processes: self.processes.run(),
            totals,
            digests,
            cards,
            card_writes_done: self.card_writes_done,
            sessions,
            tickets_changed,
            labels,
            titles,
            plans,
            attention,
            usage,
            deliveries: DeliveryStore::for_dirs(&self.dirs)
                .load()
                .unwrap_or_default(),
        })
    }
}

#[derive(Default)]
pub(super) struct Names {
    profiles: HashMap<Option<String>, Profile>,
    status_emails: HashMap<Option<String>, String>,
    shown: Vec<AccountName>,
}

pub(super) struct State {
    /// Titles of the Tickets and External tickets that running Sessions are bound to.
    pub(super) titles: HashMap<String, String>,
    /// The plan of each terminal's running Session, those that have one.
    pub(super) plans: HashMap<TerminalId, Plan>,
    pub(super) names: Names,
    /// Snapshot pruning ran once for this Workspace.
    pub(super) pruned: bool,
    pub(super) usage_totals: Usage,
    /// The open card of a Sessions view, and its window.
    pub(super) usage_card: Option<(WindowId, String)>,
    /// The Ticket sidebar is off screen: collapsed, or closed for room.
    pub(super) sidebar_hidden: bool,
    /// Shared with the poll thread, which reads the logs and transcripts.
    pub(super) ticker: Arc<Mutex<TickerState>>,
    /// A poll has come in, so what the chips hold is real.
    pub(super) polled: bool,
    pub(super) poll_every: std::time::Duration,
}

impl State {
    pub(super) fn new() -> Self {
        Self {
            titles: HashMap::new(),
            plans: HashMap::new(),
            names: Default::default(),
            pruned: false,
            usage_totals: Usage::new(),
            usage_card: None,
            sidebar_hidden: false,
            ticker: Arc::default(),
            polled: false,
            poll_every: POLL_EVERY,
        }
    }
}

impl TerminalArea {
    pub(crate) fn account_names(&self) -> &[AccountName] {
        &self.polling.names.shown
    }

    pub(crate) fn account_profile(&self, id: Option<&str>) -> Profile {
        let known = self.polling.names.profiles.get(&id.map(str::to_owned));
        known.cloned().unwrap_or_default()
    }

    pub(crate) fn note_status_email(
        &mut self,
        id: Option<String>,
        email: Option<String>,
        cx: &mut Context<Self>,
    ) {
        match email {
            Some(email) => self.polling.names.status_emails.insert(id, email),
            None => self.polling.names.status_emails.remove(&id),
        };
        if self.name_accounts() {
            cx.notify();
        }
    }

    pub(super) fn name_accounts(&mut self) -> bool {
        let Some((_, settings)) = &self.context else {
            return false;
        };
        let shown = accounts::account_names(
            settings,
            &|id| {
                let email = self.polling.names.status_emails.get(&id.map(str::to_owned));
                email.cloned()
            },
            &|id| self.account_profile(id),
        );
        let changed = shown != self.polling.names.shown;
        self.polling.names.shown = shown;
        changed
    }

    fn profile_source(&self) -> Option<accounts::First> {
        if cfg!(test) {
            self.first_account.clone()
        } else {
            self.first_account()
        }
    }

    /// Every [`HEADER_EVERY`]: reads each terminal's folder and branch off the UI thread.
    pub(super) fn start_headers(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut branches = Branches::new();
            loop {
                let kept = std::mem::take(&mut branches);
                let Ok((job, epoch)) =
                    this.update(cx, |a, _| (a.header_job(kept), a.headers_epoch))
                else {
                    break;
                };
                if let Some(job) = job {
                    let (headers, used) = cx
                        .background_executor()
                        .spawn(async move { job.run() })
                        .await;
                    branches = used;
                    let applied = this.update(cx, |a, acx| {
                        if a.headers_epoch == epoch && a.headers != headers {
                            for (id, header) in &headers {
                                #[cfg(test)]
                                if a.claude_held {
                                    break;
                                }
                                if let Some(t) = a.service.get(*id) {
                                    t.set_claude_seen(header.claude);
                                }
                            }
                            a.headers = headers;
                            a.check_closing(acx);
                            a.restore_changed(acx);
                            acx.notify();
                        }
                    });
                    if applied.is_err() {
                        break;
                    }
                }
                cx.background_executor().timer(HEADER_EVERY).await;
            }
        })
        .detach();
    }

    /// `None` while there is no terminal to read.
    fn header_job(&self, branches: Branches) -> Option<HeaderJob> {
        let (ws, _) = self.context.as_ref()?;
        let terminals: Vec<_> = self
            .views
            .keys()
            .filter_map(|id| Some((*id, self.service.get(*id)?)))
            .collect();
        if terminals.is_empty() {
            return None;
        }
        let docs = self
            .chips()
            .iter()
            .filter_map(|c| Some((c.terminal, doc_target(&c.binding)?)))
            .collect();
        Some(HeaderJob {
            ws: ws.clone(),
            terminals,
            docs,
            branches,
        })
    }

    pub(crate) fn set_poll_every(&mut self, every: std::time::Duration) {
        self.polling.poll_every = every;
    }

    /// Every `poll_every`: reads new Session events (raising drift cards, ending stale
    /// Sessions) off the UI thread, then refreshes tab titles and the card badge.
    ///
    /// At `let Ok(job) = this.update(cx, |a, acx|`: Here and not after the poll, which may keep
    /// failing.
    pub(super) fn start_polling(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(every) = this.update(cx, |a, _| a.polling.poll_every) else {
                    break;
                };
                cx.background_executor().timer(every).await;
                let Ok(job) = this.update(cx, |a, acx| {
                    a.check_awake(Instant::now(), acx);
                    a.check_closing(acx);
                    a.check_background(acx);
                    a.poll_job()
                }) else {
                    break;
                };
                let Some(job) = job else { continue };
                let result = cx
                    .background_executor()
                    .spawn(async move { job.run() })
                    .await;
                if this.update(cx, |a, acx| a.apply_poll(result, acx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn poll_job(&mut self) -> Option<PollJob> {
        let (ws, settings) = self.context.clone()?;
        let prune_days = (!self.polling.pruned).then(|| settings.snapshot_prune_days());
        self.polling.pruned = true;
        Some(PollJob {
            first: self.profile_source(),
            processes: self.process_job(&settings),
            prune_days,
            ws,
            dirs: self.dirs.clone(),
            settings,
            live: self.service.ids().iter().map(|t| t.0).collect(),
            ticker: Arc::clone(&self.polling.ticker),
            wanted: self.wanted_usage(),
            card_writes_done: self.card_writes_done,
        })
    }

    fn process_job(&self, settings: &Settings) -> ProcessJob {
        ProcessJob {
            watch: Arc::clone(&self.running.watch),
            agent_command: settings.agent_command.clone(),
            ports: self.running.ports_wanted(),
            service: self.service.clone(),
        }
    }

    /// `window` opened or closed the list of processes: ports are read only while it is open.
    pub fn want_ports(&mut self, window: WindowId, on: bool, cx: &mut Context<Self>) {
        if self.running.want_ports(window, on) && on {
            self.read_processes(cx);
        }
    }

    /// Reads the processes now, off the UI thread, without waiting for the next poll.
    fn read_processes(&mut self, cx: &mut Context<Self>) {
        let Some((_, settings)) = &self.context else {
            return;
        };
        let job = self.process_job(settings);
        cx.spawn(async move |this, cx| {
            let scan = cx
                .background_executor()
                .spawn(async move { job.run() })
                .await;
            let _ = this.update(cx, |a, acx| {
                if a.running.apply(scan) {
                    acx.notify();
                }
            });
        })
        .detach();
    }

    /// The user pressed **Stop** on an entry. Nothing else stops one.
    pub fn stop_process(&mut self, key: processes_panel::Key, cx: &mut Context<Self>) {
        let Some(left) = self.running.begin_stop(key) else {
            return;
        };
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { processes::stop(&left).map_err(|e| e.to_string()) })
                .await;
            let stopped = result.is_ok();
            let Ok(()) = this.update(cx, |a, acx| {
                a.running.end_stop(key, result);
                a.read_processes(acx);
                acx.notify();
            }) else {
                return;
            };
            if stopped {
                cx.background_executor().timer(PULSE).await;
                let _ = this.update(cx, |a, acx| {
                    a.running.remove(key);
                    acx.notify();
                });
            }
        })
        .detach();
    }

    /// The usage lines on screen: the Ticket detail (and a Ticket's cards), and the open
    /// Session card with its Ticket.
    fn wanted_usage(&self) -> Vec<Subject> {
        let tickets = self.tickets_enabled();
        let mut wanted = Vec::new();
        if tickets
            && (!self.polling.sidebar_hidden || self.cards_open)
            && let Some(id) = &self.detail_ticket
        {
            wanted.push(Subject::Ticket(id.clone()));
        }
        if self.cards_open
            && let Some((window, id)) = &self.polling.usage_card
            && *window == self.cards_window
            && let Some(record) = self.sessions.iter().find(|r| r.id == *id)
        {
            wanted.push(Subject::Session(id.clone()));
            if let Some(ticket) = chips::shown_binding(&record.binding, tickets).id() {
                let ticket = Subject::Ticket(ticket.to_owned());
                if !wanted.contains(&ticket) {
                    wanted.push(ticket);
                }
            }
        }
        wanted
    }

    /// At `changed |= !std::mem::replace(&mut self.polling.polled, …`: The first poll fills the chips;
    /// nothing in it is news.
    ///
    /// Usage is compared with `UsageReport::same_data`: `now` moves on every poll, nested too.
    pub(super) fn apply_poll(&mut self, result: Option<PollResult>, cx: &mut Context<Self>) {
        let Some(result) = result else { return };
        self.polled_at = Instant::now();
        let tickets = self.tickets_enabled();
        let attention_before = self.attention.clone();
        let mut changed = false;
        // Cards read before a write finished would undo its patch; the next poll has them.
        if result.card_writes_done == self.card_writes_done {
            let cards = visible_cards(result.cards, tickets);
            changed = cards != self.cards;
            self.cards = cards;
        }
        if result.sessions != self.sessions {
            self.sessions = result.sessions;
            self.restore_changed(cx);
            cx.emit(AreaEvent::SessionsChanged);
        }
        if result.tickets_changed {
            cx.emit(AreaEvent::TicketsChanged);
        }
        changed |= !std::mem::replace(&mut self.polling.polled, true);
        changed |= result.attention != self.attention || !result.usage.same_data(&self.usage);
        self.attention = result.attention;
        self.session_signals(&attention_before, cx);
        self.polling.names.profiles = result.profiles;
        changed |= self.name_accounts();
        let cards = self.cards.clone();
        self.decision_signals(&cards, cx);
        self.check_idle(OffsetDateTime::now_utc(), cx);
        self.usage = result.usage;
        self.check_limit(cx);
        self.phone_signals(Instant::now(), cx);
        if result.totals != self.polling.usage_totals {
            self.polling.usage_totals = result.totals;
            cx.emit(AreaEvent::UsageRead);
            changed = true;
        }
        changed |= result.titles != self.polling.titles;
        self.polling.titles = result.titles;
        changed |= result.plans != self.polling.plans;
        self.polling.plans = result.plans;
        for (terminal, label) in result.labels {
            let id = TerminalId(terminal);
            if let Some(current) = self.session_labels.get_mut(&id)
                && *current != label
            {
                *current = label;
                changed = true;
            }
        }
        changed |= self.running.apply(result.processes) || self.running.ports_wanted();
        changed |= result.digests != self.digests;
        self.digests = result.digests;
        self.take_in_warnings(cx);
        self.deliveries = result.deliveries;
        changed |= self.pump_deliveries(None, cx);
        changed |= self.fresh_tick(cx);
        if changed {
            cx.notify();
        }
    }

    /// Writes `usage.json` when it has unsaved changes, and the running Sessions' usage
    /// records.
    pub(super) fn save_usage(&self) {
        let mut ticker = lock(&self.polling.ticker);
        ticker.save(&self.dirs);
        if let Some((ws, _)) = &self.context {
            ticker.records.record_running(
                ws,
                &self.dirs,
                &self.sessions,
                std::process::id(),
                OffsetDateTime::now_utc(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn a_poll_older_than_an_answer_leaves_the_card_resolved(cx: &mut gpui::TestAppContext) {
        use kiln_core::cards::{CardKind, CardOption};

        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path().join("ws");
        std::fs::create_dir_all(&root).expect("mkdir");
        let ws = Workspace::init(&root, "kiln").expect("workspace");
        let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
        let store = CardStore::new(dirs.cards_file());
        let mut card = Card::new(CardKind::Decision, "Which one?", workspace_key_of(&ws));
        card.meta = serde_json::json!({"type": DECISION_META});
        card.options = vec![CardOption {
            key: "1".to_owned(),
            label: "This one".to_owned(),
            gives: None,
            gets: None,
            effect: None,
            recommended: true,
        }];
        store.append_created(&card).expect("card");
        cx.update(crate::init_app);
        let cx = cx.add_empty_window();
        let area = cx.update(|window, cx| {
            cx.new(|cx| TerminalArea::new(&dirs, ws.clone(), Settings::default(), window, cx))
        });
        let poll = |a: &mut TerminalArea| a.poll_job().and_then(PollJob::run).expect("poll");
        area.update(cx, |a, cx| {
            let first = poll(a);
            a.apply_poll(Some(first), cx);
        });
        let old = area.update(cx, |a, _| poll(a));
        let resolved = area.update(cx, |a, cx| a.resolve_card_option(&card.id, "1", cx));
        cx.run_until_parked();
        assert_eq!(resolved.try_recv(), Ok(true));
        area.update(cx, |a, cx| {
            a.apply_poll(Some(old), cx);
            assert!(!a.cards()[0].is_open());
        });
        let next = Card::new(CardKind::Info, "Later", workspace_key_of(&ws));
        store.append_created(&next).expect("card");
        area.update(cx, |a, cx| {
            let fresh = poll(a);
            a.apply_poll(Some(fresh), cx);
            assert_eq!(a.cards().len(), 2);
        });
    }

    #[gpui::test]
    fn session_events_are_read_every_two_seconds(cx: &mut gpui::TestAppContext) {
        assert_eq!(POLL_EVERY, std::time::Duration::from_secs(2));
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path().join("ws");
        std::fs::create_dir_all(&root).expect("mkdir");
        let ws = Workspace::init(&root, "kiln").expect("workspace");
        let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
        cx.update(crate::init_app);
        let cx = cx.add_empty_window();
        let area = cx.update(|window, cx| {
            cx.new(|cx| TerminalArea::new(&dirs, ws, Settings::default(), window, cx))
        });
        area.read_with(cx, |a, _| {
            assert_eq!(a.polling.poll_every, std::time::Duration::from_secs(2));
        });
    }
}
