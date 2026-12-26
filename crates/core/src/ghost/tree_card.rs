use std::collections::{BTreeMap, BTreeSet};
use std::time::SystemTime;

use serde_json::{Map, Value, json};

use crate::cards::{Card, CardKind, CardLog, CardStore};
use crate::decide;
use crate::dirs::Dirs;
use crate::error::Result;
use crate::index::{FileStat, Index, IndexedTicket, scan};
use crate::result::{META_TYPE, add_facts, is_result, options, session_facts};
use crate::result_record::{
    Content, HEADLINE_CHARS, MAX_NOTES, NOTE_CHARS, Outcome, Part, PartState, ResultFacts,
    ResultRecord, TreeState, merge_content, plain_text,
};
use crate::session::{SessionId, SessionRecord, SessionState, is_ghost, workspace_key_of};
use crate::settings::{Repo, Settings};
use crate::ticket::{State as TicketState, Ticket, allowed_by};
use crate::workspace::Workspace;

use super::director::State;
use super::stage::Run;

const ROOT_META: &str = "ghost_root";
const COUNTED_META: &str = "counted";

struct Board<'a> {
    dirs: &'a Dirs,
    ws: &'a Workspace,
    index: &'a Index,
    repos: &'a [Repo],
    key: String,
    tickets: Vec<IndexedTicket>,
    sessions: Vec<SessionRecord>,
    ghosts: BTreeSet<String>,
    facts: BTreeMap<String, ResultFacts>,
    log: CardLog,
}

fn bound<'a>(
    sessions: &'a [SessionRecord],
    ticket: &str,
) -> impl Iterator<Item = &'a SessionRecord> {
    sessions
        .iter()
        .rev()
        .filter(move |s| s.binding.id() == Some(ticket))
}

fn reported_on(log: &CardLog, key: &str, session: &str) -> bool {
    log.cards
        .iter()
        .any(|c| c.workspace == key && is_result(c) && !c.is_open() && counted_on(c, session))
}

fn fresh<'a>(bound: &[&'a SessionRecord], log: &CardLog, key: &str) -> Vec<&'a SessionRecord> {
    let new = bound.iter().copied();
    new.filter(|s| !reported_on(log, key, &s.id)).collect()
}

fn unchanged(part: &Part, fresh: &[&SessionRecord]) -> bool {
    part.facts.sessions.iter().eq(fresh.iter().map(|s| &s.id))
        && fresh.iter().all(|s| s.state == SessionState::Ended)
}

pub(super) fn root_of(card: &Card) -> Option<&str> {
    card.meta.get(ROOT_META).and_then(Value::as_str)
}

fn finished(run: &Run) -> bool {
    run.pr.is_some() || run.failed
}

fn lists(card: &Card, ticket: &str) -> bool {
    card.result
        .as_ref()
        .is_some_and(|r| r.facts.tickets.iter().any(|t| t == ticket))
}

fn one_line(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    words.join(" ").chars().take(NOTE_CHARS).collect()
}

impl Board<'_> {
    fn results(&self) -> impl Iterator<Item = &Card> {
        self.log
            .cards
            .iter()
            .filter(|c| c.workspace == self.key && is_result(c))
    }

    fn open(&self) -> impl Iterator<Item = &Card> {
        self.results()
            .filter(|c| c.is_open() && root_of(c).is_some())
    }

    fn resolved(&self) -> impl Iterator<Item = &Card> {
        self.results().filter(|c| !c.is_open())
    }

    fn ticket(&self, id: &str) -> Option<&IndexedTicket> {
        self.tickets.iter().find(|t| t.id.to_string() == id)
    }

    fn allowed(&self, ticket: &IndexedTicket) -> Option<String> {
        let file = Ticket::read(&ticket.path).ok()?;
        allowed_by(self.dirs, self.ws, self.index, &file, self.repos).map(|id| id.to_string())
    }

    fn root(&self, ticket: &str) -> String {
        self.open()
            .find(|c| lists(c, ticket))
            .and_then(root_of)
            .map(str::to_owned)
            .or_else(|| self.ticket(ticket).and_then(|t| self.allowed(t)))
            .unwrap_or_else(|| ticket.to_owned())
    }

    fn has_children(&self, id: &str) -> bool {
        self.tickets
            .iter()
            .any(|t| t.parent.as_ref().is_some_and(|p| p.to_string() == id))
    }

    fn is_under(&self, ticket: &IndexedTicket, root: &str) -> bool {
        let mut seen = BTreeSet::new();
        let mut next = ticket.parent.clone();
        while let Some(id) = next.map(|p| p.to_string()) {
            if id == root {
                return true;
            }
            if !seen.insert(id.clone()) {
                break;
            }
            next = self.ticket(&id).and_then(|t| t.parent.clone());
        }
        false
    }

    fn part(&self, run: &Run, old: Option<&Part>) -> Option<Part> {
        let bound: Vec<&SessionRecord> = bound(&self.sessions, &run.ticket)
            .filter(|s| {
                old.is_some_and(|p| p.facts.sessions.contains(&s.id)) || self.ghosts.contains(&s.id)
            })
            .collect();
        let fresh = fresh(&bound, &self.log, &self.key);
        let reported = if bound.is_empty() {
            self.resolved()
                .any(|c| root_of(c).is_some() && lists(c, &run.ticket))
        } else {
            fresh.is_empty()
        };
        if reported {
            return None;
        }

        let ids: Vec<String> = fresh.iter().map(|s| s.id.clone()).collect();
        let facts = match old.filter(|p| unchanged(p, &fresh)) {
            Some(part) => part.facts.clone(),
            None => {
                let mut facts = ResultFacts::default();
                for (i, s) in fresh.iter().enumerate() {
                    let one = self
                        .facts
                        .get(&s.id)
                        .cloned()
                        .unwrap_or_else(|| session_facts(self.index, self.dirs, s));
                    add_facts(&mut facts, one, i == 0);
                }
                facts.tickets = vec![run.ticket.clone()];
                facts.sessions = ids;
                facts
            }
        };

        let held = self.log.held.get(&(self.key.clone(), run.ticket.clone()));
        let held = held
            .into_iter()
            .flatten()
            .filter(|(session, _)| !reported_on(&self.log, &self.key, session))
            .map(|(_, content)| content.clone())
            .reduce(merge_content);
        let title = self.ticket(&run.ticket).map(|t| t.title.as_str());
        let content = content(run, held, title.unwrap_or(&run.ticket));
        let state = if run.failed || content.outcome == Outcome::Failed {
            PartState::Failed
        } else if content.outcome == Outcome::Partial {
            PartState::Open
        } else {
            PartState::Done
        };
        Some(Part {
            ticket: Some(run.ticket.clone()),
            label: None,
            state,
            content,
            facts,
        })
    }

    fn tree(&self, root: &str, parts: &[Part], runs: &[&Run]) -> Option<TreeState> {
        let alone = |p: &Part| p.ticket.as_deref() == Some(root);
        if !self.has_children(root) && parts.iter().all(alone) {
            return None;
        }
        let mut done: BTreeSet<String> = parts.iter().filter_map(|p| p.ticket.clone()).collect();
        for card in self.resolved().filter(|c| root_of(c) == Some(root)) {
            if let Some(record) = &card.result {
                done.extend(record.facts.tickets.iter().cloned());
            }
        }
        let mut all = done.clone();
        for t in &self.tickets {
            let id = t.id.to_string();
            if all.contains(&id) || self.has_children(&id) || !self.is_under(t, root) {
                continue;
            }
            if runs.iter().any(|r| r.ticket == id)
                || t.state != TicketState::Done && self.allowed(t).is_some()
            {
                all.insert(id);
            }
        }
        let mut unfinished = runs.iter().filter(|r| !finished(r)).peekable();
        let stopped = unfinished.peek().is_some()
            && unfinished.all(|r| r.stopped)
            && !runs.iter().any(|r| r.running);
        Some(TreeState {
            total: all.len(),
            finished: done.len(),
            failed: parts
                .iter()
                .filter(|p| p.state == PartState::Failed)
                .count(),
            ended: done.len() >= all.len(),
            stopped,
        })
    }

    fn card(&self, root: &str, runs: &[&Run]) -> Option<(Card, Option<&Card>)> {
        let old = self.open().find(|c| root_of(c) == Some(root));
        let mut parts = old
            .and_then(|c| c.result.as_ref())
            .map(|r| r.parts.clone())
            .unwrap_or_default();
        for run in runs.iter().filter(|r| finished(r)) {
            let at = parts
                .iter()
                .position(|p| p.ticket.as_deref() == Some(run.ticket.as_str()));
            let Some(part) = self.part(run, at.map(|i| &parts[i])) else {
                continue;
            };
            match at {
                Some(i) => parts[i] = part,
                None => parts.push(part),
            }
        }
        if parts.is_empty() {
            return None;
        }

        let title = match self.ticket(root) {
            Some(t) => format!("{root} {}", t.title),
            None => root.to_owned(),
        };
        let content = Content {
            headline: title.chars().take(HEADLINE_CHARS).collect(),
            ..Content::default()
        };
        let tree = self.tree(root, &parts, runs);

        let mut card = old
            .cloned()
            .unwrap_or_else(|| Card::new(CardKind::Info, "", self.key.clone()));
        let mut meta = card
            .meta
            .as_object()
            .cloned()
            .unwrap_or_else(Map::<String, Value>::new);
        meta.insert("type".into(), json!(META_TYPE));
        meta.insert("handed".into(), json!(true));
        meta.insert(ROOT_META.into(), json!(root));
        if tree
            .as_ref()
            .is_none_or(|t| t.failed > 0 || t.ended || t.stopped)
        {
            meta.insert(COUNTED_META.into(), json!(true));
        }
        card.meta = Value::Object(meta);
        card.body_md = plain_text(&content, &parts);
        card.title = title;
        card.ticket = Some(root.to_owned());
        card.options = options(false);
        card.result = Some(ResultRecord {
            facts: sum(&parts),
            content,
            parts,
            tree,
        });
        Some((card, old))
    }
}

fn counted_on(card: &Card, session: &str) -> bool {
    card.result
        .as_ref()
        .is_some_and(|r| r.facts.sessions.iter().any(|s| s == session))
}

fn content(run: &Run, held: Option<Content>, ticket_title: &str) -> Content {
    let mut content = held.unwrap_or_else(|| {
        let headline = if run.title.is_empty() {
            ticket_title
        } else {
            &run.title
        };
        Content {
            headline: headline.chars().take(HEADLINE_CHARS).collect(),
            outcome: if run.failed {
                Outcome::Failed
            } else {
                Outcome::Done
            },
            notes: std::iter::once(&run.body)
                .chain(&run.problems)
                .map(|text| one_line(text))
                .filter(|text| !text.is_empty())
                .collect(),
            ..Content::default()
        }
    });
    let room = MAX_NOTES - usize::from(run.hook_change.is_some());
    content.notes.truncate(room);
    let hook = run.hook_change.as_ref();
    content
        .notes
        .extend(hook.map(|files| format!("changed {files}")));
    content
}

fn sum(parts: &[Part]) -> ResultFacts {
    let mut total = ResultFacts::default();
    let mut checks: Option<(u64, u64)> = None;
    let mut tickets = Vec::new();
    let mut sessions = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        add_facts(&mut total, part.facts.clone(), i == 0);
        if let Some((passed, failed)) = part.facts.checks {
            let have = checks.unwrap_or_default();
            checks = Some((have.0 + passed, have.1 + failed));
        }
        tickets.extend(part.ticket.clone());
        sessions.extend(part.facts.sessions.iter().cloned());
    }
    total.checks = checks;
    total.tickets = tickets;
    total.sessions = sessions;
    total
}

#[derive(PartialEq)]
struct Stamp {
    runs: String,
    repos: String,
    cards: Option<(u64, Option<SystemTime>)>,
    prefs: Option<(u64, Option<SystemTime>)>,
    tickets: Vec<FileStat>,
}

fn stamp(dirs: &Dirs, ws: &Workspace, repos: &[Repo], state: &State) -> Result<Stamp> {
    let stat = |file| {
        let meta = std::fs::metadata(file).ok();
        meta.map(|m| (m.len(), m.modified().ok()))
    };
    let mut tickets = scan(&ws.tickets_dir())?;
    tickets.sort();
    Ok(Stamp {
        runs: serde_json::to_string(&state.runs.values().collect::<Vec<_>>()).unwrap_or_default(),
        repos: format!("{repos:?}"),
        cards: stat(dirs.cards_file()),
        prefs: stat(dirs.ticket_prefs_file()),
        tickets,
    })
}

#[derive(Default)]
pub(super) struct Watch {
    seen: Option<Stamp>,
    ghosts: BTreeMap<String, bool>,
    #[cfg(test)]
    passes: usize,
    #[cfg(test)]
    reads: usize,
}

impl Watch {
    pub(super) fn refresh(
        &mut self,
        dirs: &Dirs,
        ws: &Workspace,
        settings: &Settings,
        state: &State,
    ) -> Result<()> {
        let stamp = stamp(dirs, ws, &settings.repos, state)?;
        if self.seen.as_ref() == Some(&stamp) {
            return Ok(());
        }
        let store = CardStore::new(dirs.cards_file());
        if state.runs.values().any(finished) || store.load()?.open().any(|c| root_of(c).is_some()) {
            let mut index = Index::open(ws, dirs)?;
            index.sync()?;
            index.sync_sessions(dirs, &settings.external_prefixes)?;
            self.update(dirs, ws, &index, &settings.repos, state)?;
        }
        self.seen = Some(stamp);
        Ok(())
    }

    fn is_ghost(&mut self, dirs: &Dirs, session: &SessionRecord) -> bool {
        if let Some(&known) = self.ghosts.get(&session.id) {
            return known;
        }
        #[cfg(test)]
        {
            self.reads += 1;
        }
        let ghost = SessionId::parse(&session.id).is_ok_and(|id| is_ghost(dirs, &id));
        if ghost || session.state == SessionState::Ended {
            self.ghosts.insert(session.id.clone(), ghost);
        }
        ghost
    }

    fn update(
        &mut self,
        dirs: &Dirs,
        ws: &Workspace,
        index: &Index,
        repos: &[Repo],
        state: &State,
    ) -> Result<()> {
        let store = CardStore::new(dirs.cards_file());
        let key = workspace_key_of(ws);
        let sessions = index.sessions()?;
        let before = store.load()?;
        let mut ghosts = BTreeSet::new();
        let mut facts = BTreeMap::new();
        for run in state.runs.values().filter(|r| finished(r)) {
            let mine: Vec<&SessionRecord> = bound(&sessions, &run.ticket)
                .filter(|s| self.is_ghost(dirs, s))
                .collect();
            ghosts.extend(mine.iter().map(|s| s.id.clone()));
            let new = fresh(&mine, &before, &key);
            let kept = before
                .cards
                .iter()
                .filter(|c| c.workspace == key && c.is_open() && root_of(c).is_some())
                .filter_map(|c| c.result.as_ref())
                .flat_map(|r| &r.parts)
                .any(|p| p.ticket.as_ref() == Some(&run.ticket) && unchanged(p, &new));
            if !kept {
                for s in new {
                    facts.insert(s.id.clone(), session_facts(index, dirs, s));
                }
            }
        }
        #[cfg(test)]
        {
            self.passes += 1;
        }
        let _lock = decide::lock(&store)?;
        let board = Board {
            dirs,
            ws,
            index,
            repos,
            key,
            tickets: index.list(&Default::default())?,
            sessions,
            ghosts,
            facts,
            log: store.load()?,
        };
        let mut roots: BTreeMap<String, Vec<&Run>> = BTreeMap::new();
        for run in state.runs.values() {
            roots.entry(board.root(&run.ticket)).or_default().push(run);
        }
        for root in board.open().filter_map(root_of) {
            roots.entry(root.to_owned()).or_default();
        }
        for (root, runs) in &roots {
            match board.card(root, runs) {
                Some((card, None)) => store.append_created(&card)?,
                Some((card, Some(old))) if card != *old => {
                    store.append_result(&card)?;
                    if old.put_aside && failures(&card) > failures(old) {
                        store.put_aside(&card.id, false)?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

fn failures(card: &Card) -> usize {
    card.result.as_ref().map_or(0, |r| {
        let parts = r.parts.iter();
        parts.filter(|p| p.state == PartState::Failed).count()
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use time::OffsetDateTime;

    use super::*;
    use crate::cards::{Card, CardStore, counts};
    use crate::ghost::stage::Run;
    use crate::result_record::TreeState;
    use crate::session::{Binding, StartOptions, prepare_session_opts};
    use crate::ticket::{allow_agent_ready, create_ticket, create_ticket_with, switch_agent_ready};

    struct Env {
        _tmp: tempfile::TempDir,
        ws: Workspace,
        dirs: Dirs,
    }

    fn env(children: usize) -> Env {
        let tmp = tempfile::tempdir().unwrap();
        let ws = Workspace::init(tmp.path().join("ws"), "ux").unwrap();
        let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
        let top =
            create_ticket_with(&ws, "UX", None, |t| t.labels = vec!["agent-ready".into()]).unwrap();
        allow_agent_ready(&dirs, &ws, &top).unwrap();
        for n in 0..children {
            create_ticket(&ws, format!("part {}", n + 1), Some(&top.id)).unwrap();
        }
        Env {
            _tmp: tmp,
            ws,
            dirs,
        }
    }

    fn done(ticket: &str) -> Run {
        let mut run = Run::new(ticket);
        run.pr = Some(format!("https://example.invalid/{ticket}"));
        run
    }

    fn failed(ticket: &str) -> Run {
        let mut run = Run::new(ticket);
        run.failed = true;
        run
    }

    fn stopped(ticket: &str) -> Run {
        let mut run = Run::new(ticket);
        run.stopped = true;
        run
    }

    fn state(runs: &[Run]) -> State {
        State {
            runs: runs.iter().map(|r| (r.ticket.clone(), r.clone())).collect(),
        }
    }

    fn tick(env: &Env, watch: &mut Watch, runs: &[Run]) {
        watch
            .refresh(&env.dirs, &env.ws, &Settings::default(), &state(runs))
            .unwrap();
    }

    fn go(env: &Env, runs: &[Run]) {
        tick(env, &mut Watch::default(), runs);
    }

    fn switch_off(env: &Env, id: &str) {
        let mut index = Index::open(&env.ws, &env.dirs).unwrap();
        index.sync().unwrap();
        let tickets = index.list(&Default::default()).unwrap();
        let found = tickets.iter().find(|t| t.id.to_string() == id).unwrap();
        let ticket = Ticket::read(&found.path).unwrap();
        switch_agent_ready(&env.dirs, &env.ws, &ticket, false).unwrap();
    }

    fn hand_in(env: &Env, session: &str, headline: &str, note: &str) {
        let content = Content {
            headline: headline.to_owned(),
            notes: vec![note.to_owned()],
            ..Content::default()
        };
        store(env)
            .append_ghost_result(&workspace_key_of(&env.ws), "ux-1.1", session, &content)
            .unwrap();
    }

    fn rerun_after_got_it(hands_in: bool) -> Content {
        let env = env(2);
        let first = ghost_session(&env, "ux-1.1");
        hand_in(&env, &first, "Built", "a");
        go(&env, &[done("ux-1.1")]);
        let id = only(&env).id;
        store(&env)
            .append_resolved(&id, "dismiss", OffsetDateTime::now_utc())
            .unwrap();
        let second = ghost_session(&env, "ux-1.1");
        if hands_in {
            hand_in(&env, &second, "Fixed", "b");
        }
        go(&env, &[done("ux-1.1")]);
        let cards = cards(&env);
        assert_eq!(cards.len(), 2);
        cards[1].result.as_ref().unwrap().parts[0].content.clone()
    }

    #[test]
    fn a_rerun_that_hands_nothing_in_shows_nothing_of_the_old_run() {
        let content = rerun_after_got_it(false);
        assert_eq!(content.headline, "part 1");
        assert!(content.notes.is_empty(), "{content:?}");
    }

    #[test]
    fn a_rerun_that_hands_in_gets_none_of_the_old_notes() {
        let content = rerun_after_got_it(true);
        assert_eq!(content.headline, "Fixed");
        assert_eq!(content.notes, ["b"]);
    }

    #[test]
    fn switching_a_sub_ticket_off_rebuilds_the_card() {
        let env = env(2);
        let runs = [done("ux-1.1")];
        let mut watch = Watch::default();
        for _ in 0..3 {
            tick(&env, &mut watch, &runs);
        }
        assert_eq!(tree(&only(&env)).total, 2);
        switch_off(&env, "ux-1.2");
        tick(&env, &mut watch, &runs);
        let tree = tree(&only(&env));
        assert_eq!((tree.total, tree.ended), (1, true));
    }

    #[test]
    fn a_watch_rebuilds_only_after_a_change() {
        let env = env(3);
        let mut settings = Settings::default();
        let mut runs = vec![done("ux-1.1")];
        let mut watch = Watch::default();
        let mut after = |settings: &Settings, runs: &[Run]| {
            let mut pass = || {
                let before = watch.passes;
                watch
                    .refresh(&env.dirs, &env.ws, settings, &state(runs))
                    .unwrap();
                watch.passes - before
            };
            let first = pass();
            pass();
            (first, pass())
        };
        assert_eq!(after(&settings, &runs), (1, 0));
        assert_eq!(after(&settings, &runs), (0, 0));
        runs.push(done("ux-1.2"));
        assert_eq!(after(&settings, &runs), (1, 0));
        create_ticket(&env.ws, "other", None).unwrap();
        assert_eq!(after(&settings, &runs), (1, 0));
        switch_off(&env, "ux-1.3");
        assert_eq!(after(&settings, &runs), (1, 0));
        settings.repos.push(Repo {
            path: env.ws.root().join("repo"),
            ..Repo::default()
        });
        assert_eq!(after(&settings, &runs), (1, 0));
    }

    fn ghost_session(env: &Env, ticket: &str) -> String {
        let settings = Settings {
            agent_command: "claude".into(),
            ..Settings::default()
        };
        let options = StartOptions {
            ghost: true,
            snapshot: false,
            ..StartOptions::default()
        };
        prepare_session_opts(
            &env.ws,
            &env.dirs,
            &settings,
            std::path::Path::new("kiln-hook"),
            Binding::Ticket(ticket.into()),
            env.ws.root(),
            &options,
        )
        .unwrap()
        .id
        .to_string()
    }

    #[test]
    fn ticks_with_nothing_changed_read_no_session_log() {
        let env = env(2);
        ghost_session(&env, "ux-1.1");
        let runs = [done("ux-1.1")];
        let mut watch = Watch::default();
        tick(&env, &mut watch, &runs);
        tick(&env, &mut watch, &runs);
        assert_eq!((watch.passes, watch.reads), (2, 1));
        tick(&env, &mut watch, &runs);
        tick(&env, &mut watch, &runs);
        assert_eq!((watch.passes, watch.reads), (2, 1));
        let id = only(&env).id;
        store(&env)
            .append_resolved(&id, "dismiss", OffsetDateTime::now_utc())
            .unwrap();
        for _ in 0..3 {
            tick(&env, &mut watch, &runs);
        }
        assert_eq!((watch.passes, watch.reads), (3, 1));
    }

    #[test]
    fn a_part_that_fails_takes_a_tree_card_off_put_aside() {
        let env = env(3);
        go(&env, &[done("ux-1.1")]);
        store(&env).put_aside(&only(&env).id, true).unwrap();
        go(&env, &[done("ux-1.1"), done("ux-1.2")]);
        assert!(only(&env).put_aside);
        go(&env, &[done("ux-1.1"), failed("ux-1.2")]);
        assert!(!only(&env).put_aside);
    }

    fn store(env: &Env) -> CardStore {
        CardStore::new(env.dirs.cards_file())
    }

    fn cards(env: &Env) -> Vec<Card> {
        store(env).load().unwrap().cards
    }

    fn only(env: &Env) -> Card {
        let mut cards = cards(env);
        assert_eq!(cards.len(), 1);
        cards.remove(0)
    }

    fn tree(card: &Card) -> TreeState {
        card.result.as_ref().unwrap().tree.clone().unwrap()
    }

    fn parts(card: &Card) -> usize {
        card.result.as_ref().unwrap().parts.len()
    }

    #[test]
    fn a_later_hand_in_does_not_erase_the_builds() {
        let env = env(1);
        let store = CardStore::new(env.dirs.cards_file());
        let key = crate::session::workspace_key_of(&env.ws);
        for (session, headline, note) in [
            ("one", "Built", "a"),
            ("two", "Fixed", "b"),
            ("two", "Fixed", "c"),
        ] {
            let content = crate::result_record::Content {
                headline: headline.to_owned(),
                notes: vec![note.to_owned()],
                ..Default::default()
            };
            store
                .append_ghost_result(&key, "ux-1.1", session, &content)
                .unwrap();
        }
        go(&env, &[done("ux-1.1")]);
        let content = only(&env).result.unwrap().parts[0].content.clone();
        assert!(content.notes.contains(&"a".to_owned()), "{content:?}");
        assert!(content.notes.contains(&"c".to_owned()), "{content:?}");
        assert!(!content.notes.contains(&"b".to_owned()), "{content:?}");
        assert_eq!(content.headline, "Fixed");
    }

    #[test]
    fn the_first_finished_part_makes_the_card() {
        let env = env(4);
        go(&env, &[done("ux-1.1")]);
        let card = only(&env);
        assert_eq!(card.ticket.as_deref(), Some("ux-1"));
        let tree = tree(&card);
        assert_eq!((tree.total, tree.finished, tree.ended), (4, 1, false));
        assert!(!counts(&card));
    }

    #[test]
    fn a_failed_part_makes_it_count_at_once() {
        let all = env(4);
        go(
            &all,
            &[
                done("ux-1.1"),
                done("ux-1.2"),
                done("ux-1.3"),
                failed("ux-1.4"),
            ],
        );
        let tree_all = tree(&only(&all));
        assert_eq!(
            (tree_all.finished, tree_all.failed, tree_all.ended),
            (4, 1, true)
        );
        let one = env(4);
        go(&one, &[failed("ux-1.4")]);
        assert!(counts(&only(&one)));
    }

    #[test]
    fn a_stopped_tree_counts() {
        let env = env(4);
        go(
            &env,
            &[
                done("ux-1.1"),
                done("ux-1.2"),
                stopped("ux-1.3"),
                stopped("ux-1.4"),
            ],
        );
        let card = only(&env);
        assert!(tree(&card).stopped);
        assert!(counts(&card));
    }

    #[test]
    fn a_second_update_changes_nothing() {
        let env = env(4);
        go(&env, &[done("ux-1.1")]);
        assert_eq!(parts(&only(&env)), 1);
        let len = std::fs::metadata(env.dirs.cards_file()).unwrap().len();
        go(&env, &[done("ux-1.1")]);
        assert_eq!(parts(&only(&env)), 1);
        assert_eq!(std::fs::metadata(env.dirs.cards_file()).unwrap().len(), len);
    }

    #[test]
    fn two_parts_at_once_share_one_card() {
        let env = env(4);
        let both = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            for ticket in ["ux-1.1", "ux-1.2"] {
                let (env, both) = (&env, &both);
                scope.spawn(move || {
                    both.wait();
                    go(env, &[done(ticket)]);
                });
            }
        });
        go(&env, &[done("ux-1.1")]);
        go(&env, &[done("ux-1.2")]);
        assert_eq!(parts(&only(&env)), 2);
    }

    #[test]
    fn got_it_does_not_bring_old_parts_back() {
        let env = env(4);
        let mut runs = vec![done("ux-1.1"), done("ux-1.2")];
        go(&env, &runs);
        let id = only(&env).id;
        store(&env)
            .append_resolved(&id, "dismiss", OffsetDateTime::now_utc())
            .unwrap();
        go(&env, &runs);
        assert_eq!(cards(&env).len(), 1);
        runs.push(done("ux-1.3"));
        go(&env, &runs);
        let cards = cards(&env);
        assert_eq!(cards.len(), 2);
        assert_eq!(parts(&cards[1]), 1);
    }

    #[test]
    fn a_lone_ticket_has_one_card() {
        let env = env(0);
        go(&env, &[done("ux-1")]);
        go(&env, &[done("ux-1")]);
        let card = only(&env);
        assert_eq!(card.result.as_ref().unwrap().tree, None);
        assert!(counts(&card));
    }

    #[test]
    fn a_part_without_a_hand_in_tells_the_report() {
        let env = env(4);
        let mut run = done("ux-1.1");
        run.title = "Add x".into();
        run.body = "Did x".into();
        run.problems = vec!["no tests".into()];
        run.hook_change = Some(".claude/settings.json".into());
        go(&env, &[run]);
        let card = only(&env);
        let content = &card.result.as_ref().unwrap().parts[0].content;
        assert_eq!(content.headline, "Add x");
        assert_eq!(
            content.notes,
            ["Did x", "no tests", "changed .claude/settings.json"]
        );
    }
}
