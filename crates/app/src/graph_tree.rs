//! The Ghosts panel's Tree view (60.1, `docs/UI.md`, "Ghosts panel"): each parent with open
//! work and its sub-Tickets, one line each, which grows in place. The graph is `core`'s; this
//! maps what the app has onto its inputs.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui::accesskit::Role;
use gpui::{
    AnyElement, Context, Entity, FontWeight, Hsla, IntoElement, Pixels, Render, SharedString,
    Subscription, WeakEntity, Window, div, prelude::*, px, rems,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme, Icon, IconNamed, Sizable};
use kiln_core::cards::Card;
use kiln_core::ghost::director::load_state_of;
use kiln_core::ghost::stage::Stage;
use kiln_core::graph::{Agent, Ghost, Graph, Node, Pull, PullState, Sources, Status};
use kiln_core::index::{Index, ListQuery};
use kiln_core::pr_card::{self, PrFacts};
use kiln_core::session::{Binding, SessionRecord, SessionState, workspace_key_of};
use kiln_core::settings::Settings;
use kiln_core::ticket::{Ticket, TicketId, resolve_repo};
use kiln_core::usage::format_tokens;
use kiln_core::{Dirs, Workspace};

use crate::image_view::MarkdownImage;
use crate::motion::{IconSwap, expand};
use crate::page_shots_view;
use crate::terminal_area::TerminalArea;
use crate::tokens::{self, HIT_TARGET, radius, space, text};

/// How long after a read the next one may start, while the tree is drawn.
const READ_AGAIN: Duration = Duration::from_secs(3);
/// Deeper lines are indented no further, so that they keep room for their title.
const MAX_INDENT: usize = 10;
const PICTURE_WIDTH: f32 = 120.0;
const BUTTON_TEXT_REMS: f32 = 0.875;
const BUTTON_PADDING_REMS: f32 = 0.5;
const BUTTON_GAP_REMS: f32 = 0.25;

/// What a read of the Workspace and the Ghosts' state found.
#[derive(Debug, Clone, Default, PartialEq)]
struct Loaded {
    root: PathBuf,
    tickets: Vec<Ticket>,
    ghosts: Vec<Ghost>,
    pulls: Vec<Pull>,
    /// The repository's name, per Ticket.
    repos: BTreeMap<TicketId, String>,
    /// Tokens per stage of a Ticket's Ghost.
    costs: BTreeMap<TicketId, Vec<(&'static str, u64)>>,
    /// Addresses of the Ghosts' pull requests, by Ticket and number.
    urls: BTreeMap<(TicketId, u64), String>,
}

/// Reads files: call it off the UI thread.
fn load(ws: &Workspace, dirs: &Dirs, settings: &Settings) -> kiln_core::Result<Loaded> {
    let mut index = Index::open(ws, dirs)?;
    index.sync()?;
    let mut loaded = Loaded {
        root: ws.root().to_path_buf(),
        ..Loaded::default()
    };
    for found in index.list(&ListQuery::default())? {
        let Ok(ticket) = Ticket::read(&found.path) else {
            continue;
        };
        if let Some((value, _)) = index.repo_of(&ticket.id)? {
            let name = resolve_repo(&settings.repos, &value).map_or(value, |r| r.name);
            loaded.repos.insert(ticket.id.clone(), name);
        }
        loaded.tickets.push(ticket);
    }
    let (state, _) = load_state_of(dirs, ws)?;
    for run in state.runs.values() {
        let Ok(ticket) = TicketId::parse(&run.ticket) else {
            continue;
        };
        let stage = run.stage();
        // Queued or stopped between two steps: no agent works on it.
        let idle = !run.running
            && (run.stopped || run.todo.is_step())
            && !matches!(
                stage,
                Stage::Waiting | Stage::Failed | Stage::Merged | Stage::PrOpen
            );
        if !idle {
            loaded.ghosts.push(Ghost {
                ticket: ticket.clone(),
                stage,
            });
        }
        if let Some(url) = &run.pr {
            loaded.pulls.push(Pull {
                ticket: ticket.clone(),
                number: run.number,
                state: if run.merged {
                    PullState::Merged
                } else {
                    PullState::Open
                },
            });
            loaded
                .urls
                .insert((ticket.clone(), run.number), url.clone());
        }
        let costs: Vec<_> = [
            Stage::Investigating,
            Stage::Implementing,
            Stage::Testing,
            Stage::Reviewing,
            Stage::Fixing,
        ]
        .into_iter()
        .filter_map(|s| Some((s.label(), *run.tokens.get(s.name())?)))
        .collect();
        if !costs.is_empty() {
            loaded.costs.insert(ticket, costs);
        }
    }
    Ok(loaded)
}

/// The Ticket a Session of the Workspace `workspace` is bound to.
fn bound(session: &SessionRecord, workspace: &str) -> Option<TicketId> {
    match &session.binding {
        Binding::Ticket(id) if session.workspace == workspace => TicketId::parse(id).ok(),
        _ => None,
    }
}

/// The Tickets' Sessions, as the graph takes them.
fn agents(
    sessions: &[SessionRecord],
    workspace: &str,
    waits: impl Fn(&SessionRecord) -> bool,
) -> Vec<Agent> {
    sessions
        .iter()
        .filter_map(|s| {
            let live = s.state != SessionState::Ended;
            Some(Agent {
                ticket: bound(s, workspace)?,
                live,
                waiting: live && waits(s),
            })
        })
        .collect()
}

/// The pull request of a card, and the card's ID.
pub(crate) fn card_pulls(area: &TerminalArea) -> Vec<(Pull, PrFacts, String)> {
    pulls_of(area.cards())
}

fn pulls_of(cards: &[Card]) -> Vec<(Pull, PrFacts, String)> {
    let mut seen = HashSet::new();
    let mut newest: Vec<_> = cards
        .iter()
        .rev()
        .filter_map(|card| {
            let facts = PrFacts::of(card)?;
            let note = card.resolved.as_ref().and_then(|r| r.text.as_deref());
            let state = match note {
                Some(pr_card::MERGED) => PullState::Merged,
                Some(pr_card::CLOSED) => PullState::Closed,
                _ => PullState::Open,
            };
            let pull = Pull {
                ticket: TicketId::parse(card.ticket.as_deref()?).ok()?,
                number: facts.number,
                state,
            };
            Some((pull, facts, card.id.clone()))
        })
        .filter(|(pull, facts, _)| {
            seen.insert((pull.ticket.clone(), facts.repo.clone(), facts.number))
        })
        .collect();
    newest.reverse();
    newest
}

/// A card that says a pull request ended outweighs a run that has not heard of it yet.
fn merged_pulls(run: &[Pull], cards: &[(Pull, PrFacts, String)]) -> Vec<Pull> {
    let carded = |p: &Pull| {
        cards
            .iter()
            .any(|(c, ..)| c.ticket == p.ticket && c.number == p.number)
    };
    let mut all: Vec<Pull> = run.iter().filter(|p| !carded(p)).cloned().collect();
    all.extend(cards.iter().map(|(c, ..)| c.clone()));
    all
}

/// The status in words, for the tooltip and the accessible name.
pub fn word(node: &Node) -> String {
    match node.status {
        Status::NotStarted => match node.blockers.first() {
            Some(by) => format!("Blocked by {by}"),
            None => "Not started".to_owned(),
        },
        Status::Working => "Agent working".to_owned(),
        Status::NeedsYou => "Needs you".to_owned(),
        Status::Review => "Waiting for your review".to_owned(),
        Status::Failed => "Failed".to_owned(),
        Status::Done => "Done".to_owned(),
    }
}

/// The icon of a status; a lock for a Ticket that another holds back.
pub fn icon(node: &Node) -> &'static str {
    match node.status {
        Status::NotStarted if !node.blockers.is_empty() => "icons/lock.svg",
        Status::NotStarted => "icons/circle.svg",
        Status::Working => crate::assets::WORKING_ICON,
        Status::NeedsYou => "icons/hand.svg",
        Status::Review => "icons/git-pull-request.svg",
        Status::Failed => "icons/close.svg",
        Status::Done => "icons/check.svg",
    }
}

struct IconPath(&'static str);

impl IconNamed for IconPath {
    fn path(self) -> SharedString {
        self.0.into()
    }
}

fn buttons(session: bool, pull: bool, tickets: bool, as_graph: bool) -> Vec<&'static str> {
    [
        (session, "Open Session"),
        (pull, "Pull request"),
        (tickets, "Ticket"),
        (as_graph, "Open as graph"),
    ]
    .into_iter()
    .filter_map(|(on, name)| on.then_some(name))
    .collect()
}

fn fold_mark(folded: bool, id: &str) -> (&'static str, &'static str, String) {
    let (path, label) = if folded {
        ("icons/chevron-right.svg", "Unfold")
    } else {
        ("icons/chevron-down.svg", "Fold")
    };
    (path, label, format!("{label} {id}"))
}

fn remember(graph: &Graph, first: &mut HashMap<TicketId, bool>) {
    for row in graph.tree() {
        if row.has_children {
            first
                .entry(graph.nodes[row.node].id.clone())
                .or_insert(row.finished);
        }
    }
}

/// The lines shown: the branches under a folded Ticket are left out. A finished branch starts
/// folded; `chosen` holds what the user folded or unfolded, which stays when a branch finishes.
fn shown(
    graph: &Graph,
    chosen: &HashMap<TicketId, bool>,
    first: &HashMap<TicketId, bool>,
) -> Vec<(kiln_core::graph::Row, bool, bool)> {
    let mut under: Option<usize> = None;
    graph
        .tree()
        .into_iter()
        .map(|row| {
            let id = &graph.nodes[row.node].id;
            let choice = chosen.get(id).or_else(|| first.get(id));
            let folded = row.has_children && choice.copied().unwrap_or(row.finished);
            if under.is_some_and(|depth| row.depth <= depth) {
                under = None;
            }
            let visible = under.is_none();
            if visible && folded {
                under = Some(row.depth);
            }
            (row, visible, folded)
        })
        .collect()
}

fn agents_in(area: &TerminalArea) -> Vec<Agent> {
    let workspace = area.workspace().map(workspace_key_of).unwrap_or_default();
    agents(area.sessions(), &workspace, |s| {
        area.session_terminal(&s.id)
            .and_then(|(_, t)| area.waiting_for(t))
            .is_some()
    })
}

struct Built {
    agents: Vec<Agent>,
    cards: Vec<(Pull, PrFacts, String)>,
    graph: Rc<Graph>,
    rows: Vec<(kiln_core::graph::Row, bool, bool)>,
}

pub struct GraphTree {
    area: Entity<TerminalArea>,
    built: Option<Built>,
    stale: bool,
    loaded: Loaded,
    error: Option<String>,
    reading: bool,
    restarted: bool,
    /// Held by the element state of whatever draws this, so it is gone once that is not drawn.
    drawn: WeakEntity<()>,
    /// Branches the user folded (`true`) or unfolded.
    chosen: HashMap<TicketId, bool>,
    first: HashMap<TicketId, bool>,
    #[cfg(test)]
    pub(crate) builds: usize,
    /// The grown lines.
    open: HashSet<TicketId>,
    /// Lines grown at least once: their details are kept, so that they can collapse.
    grown: HashSet<TicketId>,
    /// Before and after pictures of grown lines' Sessions.
    pictures: HashMap<TicketId, Vec<(&'static str, PathBuf)>>,
    _sub: Subscription,
}

impl GraphTree {
    pub fn new(area: Entity<TerminalArea>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&area, |this, _, cx| {
            this.stale = true;
            cx.notify();
        });
        Self {
            area,
            built: None,
            stale: false,
            loaded: Loaded::default(),
            error: None,
            reading: false,
            restarted: false,
            drawn: WeakEntity::new_invalid(),
            chosen: HashMap::new(),
            first: HashMap::new(),
            #[cfg(test)]
            builds: 0,
            open: HashSet::new(),
            grown: HashSet::new(),
            pictures: HashMap::new(),
            _sub: sub,
        }
    }

    /// Reads the files now and every few seconds for as long as the caller keeps drawing. Only a
    /// read that found a change draws again.
    pub(crate) fn read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drawn = window
            .use_keyed_state("graph-read", cx, |_, _| ())
            .downgrade();
        let area = self.area.read(cx);
        let Some(ws) = area.workspace().cloned() else {
            return;
        };
        if !self.loaded.root.as_os_str().is_empty() && self.loaded.root != ws.root() {
            self.loaded = Loaded::default();
            self.pictures.clear();
            self.first.clear();
            self.built = None;
        }
        if !self.reading {
            self.reading = true;
            self.restarted = true;
            self.read_on(cx);
        }
    }

    fn read_on(&mut self, cx: &mut Context<Self>) {
        let area = self.area.read(cx);
        let Some(ws) = area.workspace().cloned() else {
            self.reading = false;
            return;
        };
        let dirs = area.dirs().clone();
        let settings = area.settings().unwrap_or_default();
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_executor()
                .spawn(async move { load(&ws, &dirs, &settings) })
                .await;
            let kept = this.update(cx, |this, cx| {
                let (loaded, error) = match read {
                    Ok(loaded) => (Some(loaded), None),
                    Err(e) => (None, Some(e.to_string())),
                };
                let here = this.area.read(cx).workspace().map(Workspace::root);
                if loaded
                    .as_ref()
                    .is_some_and(|l| here != Some(l.root.as_path()))
                {
                    return;
                }
                let restarted = loaded.is_some() && std::mem::take(&mut this.restarted);
                if restarted {
                    this.first.clear();
                }
                let changed = loaded.as_ref().is_some_and(|l| *l != this.loaded);
                if restarted || changed || error != this.error {
                    this.loaded = loaded.unwrap_or_else(|| std::mem::take(&mut this.loaded));
                    this.error = error;
                    if restarted || changed {
                        this.built = None;
                    }
                    cx.notify();
                }
            });
            if kept.is_err() {
                return;
            }
            cx.background_executor().timer(READ_AGAIN).await;
            let _ = this.update(cx, |this, cx| {
                if this.drawn.upgrade().is_some() {
                    this.read_on(cx);
                } else {
                    this.reading = false;
                }
            });
        })
        .detach();
    }

    pub(crate) fn graph(&self, area: &TerminalArea, cards: &[(Pull, PrFacts, String)]) -> Graph {
        self.graph_of(&agents_in(area), cards)
    }

    fn graph_of(&self, agents: &[Agent], cards: &[(Pull, PrFacts, String)]) -> Graph {
        Graph::build(Sources {
            tickets: &self.loaded.tickets,
            agents,
            ghosts: &self.loaded.ghosts,
            pulls: &merged_pulls(&self.loaded.pulls, cards),
        })
    }

    fn build(&mut self, cx: &gpui::App) {
        let stale = std::mem::take(&mut self.stale);
        if self.built.is_some() && !stale {
            return;
        }
        let area = self.area.read(cx);
        let (agents, cards) = (agents_in(area), card_pulls(area));
        let same = |b: &Built| b.agents == agents && b.cards == cards;
        if self.built.as_ref().is_some_and(same) {
            return;
        }
        let graph = self.graph_of(&agents, &cards);
        remember(&graph, &mut self.first);
        let rows = shown(&graph, &self.chosen, &self.first);
        self.built = Some(Built {
            agents,
            cards,
            graph: Rc::new(graph),
            rows,
        });
        #[cfg(test)]
        {
            self.builds += 1;
        }
    }

    /// Folds the Ticket's branch, or unfolds it.
    pub fn fold(&mut self, ticket: &TicketId, cx: &mut Context<Self>) {
        let area = self.area.read(cx);
        let graph = self.graph(area, &card_pulls(area));
        let folded = shown(&graph, &self.chosen, &self.first)
            .into_iter()
            .find(|(row, ..)| graph.nodes[row.node].id == *ticket)
            .is_some_and(|(.., folded)| folded);
        self.chosen.insert(ticket.clone(), !folded);
        self.built = None;
        cx.notify();
    }

    pub(crate) fn is_grown(&self, ticket: &TicketId) -> bool {
        self.open.contains(ticket)
    }

    /// The repository's name of the Ticket.
    pub(crate) fn repo(&self, ticket: &TicketId) -> Option<&str> {
        self.loaded.repos.get(ticket).map(String::as_str)
    }

    /// Whether a read has found the Workspace's Tickets.
    pub(crate) fn has_read(&self) -> bool {
        !self.loaded.root.as_os_str().is_empty()
    }

    /// Grows the Ticket's line, or lets it shrink back.
    pub fn toggle(&mut self, ticket: &TicketId, cx: &mut Context<Self>) {
        if !self.open.remove(ticket) {
            self.open.insert(ticket.clone());
            self.grown.insert(ticket.clone());
            self.read_pictures(ticket.clone(), cx);
        }
        cx.notify();
    }

    /// The pictures of the Ticket's newest Session that has any.
    fn read_pictures(&mut self, ticket: TicketId, cx: &mut Context<Self>) {
        let area = self.area.read(cx);
        let Some(ws) = area.workspace().cloned() else {
            return;
        };
        let dirs = area.dirs().clone();
        let workspace = workspace_key_of(&ws);
        let mut sessions: Vec<SessionRecord> = area
            .sessions()
            .iter()
            .filter(|s| bound(s, &workspace).as_ref() == Some(&ticket))
            .cloned()
            .collect();
        sessions.sort_by_key(|s| std::cmp::Reverse(s.started_at));
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move {
                    let index = Index::open(&ws, &dirs).ok()?;
                    sessions.iter().find_map(|s| {
                        let pages = page_shots_view::read(&index, &dirs, s);
                        let page = pages.into_iter().find(|p| p.before.is_some())?;
                        let before = page.before.map(|b| ("Before", b.path));
                        Some(
                            before
                                .into_iter()
                                .chain([("After", page.after.path)])
                                .collect::<Vec<_>>(),
                        )
                    })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(found) = found {
                    this.pictures.insert(ticket, found);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The Session **Open Session** goes to: the newest that has not ended, else the newest.
    fn session_of(&self, ticket: &TicketId, area: &TerminalArea) -> Option<String> {
        let workspace = area.workspace().map(workspace_key_of)?;
        area.sessions()
            .iter()
            .filter(|s| bound(s, &workspace).as_ref() == Some(ticket))
            .max_by_key(|s| (s.state != SessionState::Ended, s.started_at))
            .map(|s| s.id.clone())
    }

    /// What a grown line or box shows. `as_graph` adds **Open as graph**, for a parent.
    pub(crate) fn details(
        &self,
        node: &Node,
        cards: &[(Pull, PrFacts, String)],
        as_graph: bool,
        zoom: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let line = |words: String| div().text_color(muted).child(words);
        let scaled = |size: Pixels| px(f32::from(size) * zoom);
        let area = self.area.read(cx);
        let session = self.session_of(&node.id, area);
        let card = cards
            .iter()
            .find(|(p, ..)| p.ticket == node.id && Some(p.number) == node.pull);
        let url = node
            .pull
            .and_then(|n| self.loaded.urls.get(&(node.id.clone(), n)).cloned());
        let checks = card.map(|(_, f, _)| {
            format!(
                "Checks: {} passed, {} failed, {} pending",
                f.checks.passed, f.checks.failed, f.checks.pending
            )
        });
        let pictures = self.pictures.get(&node.id).cloned().unwrap_or_else(|| {
            let facts = card.map(|(_, f, _)| f);
            let before = facts.and_then(|f| f.before.clone());
            let after = facts.and_then(|f| f.after.clone());
            before
                .map(|p| ("Before", PathBuf::from(p)))
                .into_iter()
                .chain(after.map(|p| ("After", PathBuf::from(p))))
                .collect()
        });
        let pictures = (!pictures.is_empty()).then(|| {
            div()
                .flex()
                .gap(scaled(space::SM))
                .children(pictures.into_iter().map(|(label, path)| {
                    div()
                        .w(px(PICTURE_WIDTH * zoom))
                        .child(div().text_size(scaled(text::CAPTION)).child(label))
                        .child(MarkdownImage {
                            path,
                            link: line("Picture not shown".to_owned()).into_any_element(),
                        })
                }))
        });
        let id = node.id.to_string();
        let button = |kind: &str, label: &'static str, icon: Option<&'static str>| {
            let icon =
                icon.map(|path| Icon::empty().path(path).size(rems(BUTTON_TEXT_REMS * zoom)));
            Button::new(SharedString::from(format!("tree-{kind}-{id}")))
                .accessibility_label(label)
                .small()
                .h(scaled(HIT_TARGET))
                .px(rems(BUTTON_PADDING_REMS * zoom))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(BUTTON_GAP_REMS * zoom))
                        .text_size(rems(BUTTON_TEXT_REMS * zoom))
                        .children(icon)
                        .child(label),
                )
        };
        let mut open_session = session.map(|session| {
            button("session", "Open Session", None).on_click(cx.listener(move |this, _, _, cx| {
                this.area.update(cx, |a, cx| a.show_session(&session, cx));
            }))
        });
        let mut pull = match (url, card.map(|c| c.2.clone())) {
            (Some(url), _) => Some(
                button("pr", "Pull request", Some("icons/external-link.svg"))
                    .on_click(move |_, _, cx| cx.open_url(&url)),
            ),
            (None, Some(card)) => Some(button("pr", "Pull request", None).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.area.update(cx, |a, cx| a.show_decision(&card, cx));
                },
            ))),
            (None, None) => None,
        };
        let ticket = node.id.to_string();
        let mut open_ticket = Some(button("ticket", "Ticket", None).on_click(cx.listener(
            move |this, _, _, cx| {
                this.area.update(cx, |a, cx| a.open_ticket(&ticket, cx));
            },
        )));
        let ticket = node.id.to_string();
        let mut open_graph = as_graph.then(|| {
            button("graph", "Open as graph", None).on_click(cx.listener(move |this, _, _, cx| {
                this.area.update(cx, |a, cx| a.open_graph_tab(&ticket, cx));
            }))
        });
        let offered = buttons(
            open_session.is_some(),
            pull.is_some(),
            area.tickets_enabled(),
            as_graph,
        );
        let blockers = (!node.blockers.is_empty()).then(|| {
            let ids: Vec<String> = node.blockers.iter().map(ToString::to_string).collect();
            line(format!("Blocked by {}", ids.join(", ")))
        });
        div()
            .flex()
            .flex_col()
            .gap(scaled(space::XS))
            .px(scaled(space::MD))
            .pb(scaled(space::SM))
            .text_size(scaled(text::SMALL))
            .children(
                self.loaded
                    .repos
                    .get(&node.id)
                    .map(|r| line(format!("Repository {r}"))),
            )
            .children(blockers)
            .children(node.pull.map(|n| line(format!("Pull request #{n}"))))
            .children(checks.map(line))
            .children(self.loaded.costs.get(&node.id).into_iter().flatten().map(
                |(stage, tokens)| {
                    line(format!("{stage} · about {} tokens", format_tokens(*tokens)))
                },
            ))
            .children(pictures)
            .child(div().flex().flex_wrap().gap(scaled(space::SM)).children(
                offered.into_iter().filter_map(|name| match name {
                    "Open Session" => open_session.take(),
                    "Pull request" => pull.take(),
                    "Ticket" => open_ticket.take(),
                    _ => open_graph.take(),
                }),
            ))
            .into_any_element()
    }

    fn line(
        &self,
        node: &Node,
        depth: usize,
        fold: Option<bool>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let (muted, hover) = (theme.muted_foreground, theme.list_hover);
        let tint: Hsla = tokens::graph_status(node.status, theme);
        let id = node.id.to_string();
        let status = word(node);
        let blockers: Vec<String> = node.blockers.iter().map(ToString::to_string).collect();
        let mut name = format!("{id} {}, {status}", node.title);
        if let Some(n) = node.pull {
            name = format!("{name}, pull request {n}");
        }
        if !blockers.is_empty() {
            name = format!("{name}, blocked by {}", blockers.join(", "));
        }
        if node.in_cycle {
            name.push_str(", in a cycle");
        }
        let open = self.open.contains(&node.id);
        let chevron = match fold {
            Some(folded) => {
                let ticket = node.id.clone();
                let (path, tip, label) = fold_mark(folded, &id);
                Button::new(SharedString::from(format!("tree-fold-{id}")))
                    .ghost()
                    .xsmall()
                    .h(HIT_TARGET)
                    .w(HIT_TARGET)
                    .icon(Icon::empty().path(path))
                    .tooltip(tip)
                    .accessibility_label(label)
                    .aria_expanded(!folded)
                    .on_click(cx.listener(move |this, _, _, cx| this.fold(&ticket, cx)))
                    .into_any_element()
            }
            None => div().flex_none().w(HIT_TARGET).into_any_element(),
        };
        let mark = IconSwap::new(
            SharedString::from(format!("tree-mark-{id}")),
            IconPath(icon(node)),
        )
        .color(tint);
        let ticket = node.id.clone();
        let tip = SharedString::from(status);
        let head = div()
            .id(SharedString::from(format!("tree-row-{id}")))
            .role(Role::Button)
            .aria_label(SharedString::from(name))
            .aria_expanded(open)
            .tab_index(0)
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(space::XS)
            .min_h(HIT_TARGET)
            .rounded(radius::MD)
            .hover(move |s| s.bg(hover))
            .focus_visible(move |s| s.bg(hover))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(&ticket, cx)))
            .child(mark)
            .child(div().font_weight(FontWeight::BOLD).child(id))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(node.title.clone()),
            )
            .children(
                node.pull
                    .map(|n| div().text_color(muted).child(format!("#{n}"))),
            )
            .children(
                (!blockers.is_empty()).then(|| div().text_color(muted).child(blockers.join(", "))),
            )
            .children(
                node.in_cycle
                    .then(|| div().text_color(muted).child("cycle")),
            );
        let indent = px(f32::from(space::MD) * depth.min(MAX_INDENT) as f32);
        div()
            .flex()
            .items_center()
            .pl(indent)
            .pr(space::SM)
            .text_size(text::SMALL)
            .child(chevron)
            .child(head)
            .into_any_element()
    }
}

impl Render for GraphTree {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.read(window, cx);
        self.build(cx);
        let lines: Vec<AnyElement> = self
            .built
            .iter()
            .flat_map(|built| built.rows.iter().map(move |row| (built, row)))
            .map(|(built, (row, visible, folded))| {
                let node = &built.graph.nodes[row.node];
                let id = node.id.to_string();
                let head = self.line(node, row.depth, row.has_children.then_some(*folded), cx);
                let details = if self.grown.contains(&node.id) {
                    self.details(node, &built.cards, row.has_children, 1.0, cx)
                } else {
                    div().into_any_element()
                };
                let grown = SharedString::from(format!("tree-grown-{id}"));
                let open = self.open.contains(&node.id);
                let body = div()
                    .child(head)
                    .child(expand(grown, open, details, window, cx));
                let line = SharedString::from(format!("tree-line-{id}"));
                expand(line, *visible, body, window, cx).into_any_element()
            })
            .collect();
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let empty = (lines.is_empty() && !self.loaded.root.as_os_str().is_empty()).then(|| {
            div()
                .px(space::MD)
                .py(space::SM)
                .text_size(text::SMALL)
                .text_color(muted)
                .child("No parent Ticket has open work.")
        });
        div()
            .flex()
            .flex_col()
            .children(self.error.clone().map(|e| {
                div()
                    .px(space::MD)
                    .text_size(text::SMALL)
                    .text_color(danger)
                    .child(e)
            }))
            .children(empty)
            .children(lines)
    }
}

#[cfg(test)]
impl GraphTree {
    /// The visible lines as `ID depth status`.
    pub(crate) fn lines(&self, cx: &gpui::App) -> Vec<String> {
        let area = self.area.read(cx);
        let graph = self.graph(area, &card_pulls(area));
        visible_lines(&graph, &shown(&graph, &self.chosen, &self.first))
    }

    /// `lines`, of the rows last built for drawing.
    pub(crate) fn drawn_lines(&self) -> Vec<String> {
        self.built
            .as_ref()
            .map(|b| visible_lines(&b.graph, &b.rows))
            .unwrap_or_default()
    }
}

#[cfg(test)]
fn visible_lines(graph: &Graph, rows: &[(kiln_core::graph::Row, bool, bool)]) -> Vec<String> {
    rows.iter()
        .filter(|(_, visible, _)| *visible)
        .map(|(row, ..)| {
            let node = &graph.nodes[row.node];
            format!("{} {} {}", node.id, row.depth, word(node))
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use kiln_core::cards::Resolution;
    use kiln_core::ticket::State;

    use super::*;
    use crate::assets::Assets;

    #[test]
    fn a_session_counts_in_its_workspace_and_waits_only_while_live() {
        let session = |workspace: &str, binding: &str, state| SessionRecord {
            id: "0000aaaaaaaa00000001".into(),
            state,
            binding: Binding::Ticket(binding.into()),
            workspace: workspace.into(),
            cwd: String::new(),
            agent: "claude".into(),
            branch: None,
            terminal: None,
            pid: None,
            started_at: kiln_core::time::OffsetDateTime::UNIX_EPOCH,
            last_event_at: None,
            ended_at: None,
            end_reason: None,
            exit_code: None,
            agent_session: None,
            events: 0,
            subagent_events: 0,
            prompts: 0,
            tools: 0,
            skipped_lines: 0,
            account: None,
        };
        let sessions = [
            session("here", "kiln-1", SessionState::Running),
            session("here", "kiln-2", SessionState::Ended),
            session("there", "kiln-3", SessionState::Running),
        ];
        let found = agents(&sessions, "here", |_| true);
        let facts: Vec<_> = found
            .iter()
            .map(|a| (a.ticket.to_string(), a.live, a.waiting))
            .collect();
        assert_eq!(
            facts,
            [
                ("kiln-1".to_owned(), true, true),
                ("kiln-2".to_owned(), false, false)
            ]
        );
    }

    #[test]
    fn a_card_outweighs_the_run_on_the_same_pull_request() {
        let pull = |number, state| Pull {
            ticket: TicketId::parse("kiln-1").unwrap(),
            number,
            state,
        };
        let cards = [(
            pull(4, PullState::Closed),
            PrFacts::default(),
            String::new(),
        )];
        let run = [pull(4, PullState::Open), pull(5, PullState::Open)];
        assert_eq!(
            merged_pulls(&run, &cards),
            [pull(5, PullState::Open), pull(4, PullState::Closed)]
        );
    }

    #[test]
    fn folding_hides_a_branch_and_a_finished_one_starts_folded() {
        let ticket = |id: &str, parent: Option<&str>, state| {
            let mut t = Ticket::new(TicketId::parse(id).unwrap(), "t");
            t.parent = parent.map(|p| TicketId::parse(p).unwrap());
            t.state = state;
            t
        };
        let tickets = [
            ticket("kiln-1", None, State::NotStarted),
            ticket("kiln-1.1", Some("kiln-1"), State::Done),
            ticket("kiln-1.1.1", Some("kiln-1.1"), State::Done),
            ticket("kiln-1.2", Some("kiln-1"), State::NotStarted),
        ];
        let graph = Graph::build(Sources {
            tickets: &tickets,
            ..Sources::default()
        });
        let visible = |chosen: &[(&str, bool)]| {
            let chosen = chosen
                .iter()
                .map(|&(i, folded)| (TicketId::parse(i).unwrap(), folded))
                .collect();
            shown(&graph, &chosen, &HashMap::new())
                .into_iter()
                .filter(|r| r.1)
                .map(|r| graph.nodes[r.0.node].id.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(visible(&[]), ["kiln-1", "kiln-1.1", "kiln-1.2"]);
        assert_eq!(
            visible(&[("kiln-1.1", false)]),
            ["kiln-1", "kiln-1.1", "kiln-1.1.1", "kiln-1.2"]
        );
        assert_eq!(visible(&[("kiln-1", true)]), ["kiln-1"]);
        let all = ["kiln-1", "kiln-1.1", "kiln-1.1.1", "kiln-1.2"];
        assert_eq!(visible(&[("kiln-1", false), ("kiln-1.1", false)]), all);
    }

    #[test]
    fn a_branch_does_not_fold_by_itself_while_shown() {
        let ticket = |id: &str, parent: Option<&str>, state| {
            let mut t = Ticket::new(TicketId::parse(id).unwrap(), "t");
            t.parent = parent.map(|p| TicketId::parse(p).unwrap());
            t.state = state;
            t
        };
        let tree = |done| {
            let state = if done { State::Done } else { State::NotStarted };
            let tickets = [
                ticket("kiln-1", None, State::NotStarted),
                ticket("kiln-1.1", Some("kiln-1"), state),
                ticket("kiln-1.1.1", Some("kiln-1.1"), state),
                ticket("kiln-1.2", Some("kiln-1"), State::NotStarted),
            ];
            Graph::build(Sources {
                tickets: &tickets,
                ..Sources::default()
            })
        };
        let mut first = HashMap::new();
        remember(&tree(false), &mut first);
        let graph = tree(true);
        remember(&graph, &mut first);
        let visible = |chosen: HashMap<TicketId, bool>| {
            shown(&graph, &chosen, &first)
                .into_iter()
                .filter(|r| r.1)
                .map(|r| graph.nodes[r.0.node].id.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            visible(HashMap::new()),
            ["kiln-1", "kiln-1.1", "kiln-1.1.1", "kiln-1.2"]
        );
        let folded = HashMap::from([(TicketId::parse("kiln-1.1").unwrap(), true)]);
        assert_eq!(visible(folded), ["kiln-1", "kiln-1.1", "kiln-1.2"]);
    }

    #[test]
    fn the_ticket_button_needs_tickets() {
        assert_eq!(buttons(false, false, false, true), ["Open as graph"]);
        assert_eq!(
            buttons(true, true, false, false),
            ["Open Session", "Pull request"]
        );
        assert_eq!(
            buttons(true, true, true, false),
            ["Open Session", "Pull request", "Ticket"]
        );
    }

    #[test]
    fn the_newest_card_speaks_for_a_pull_request() {
        let facts = PrFacts {
            repo: "one".into(),
            number: 4,
            title: "Part".into(),
            base: "main".into(),
            head: "abc".into(),
            ..PrFacts::default()
        };
        let card = |id: &str| {
            let mut card = pr_card::new_card("here", &facts);
            card.id = id.into();
            card.ticket = Some("kiln-1".into());
            card
        };
        let mut a = card("a");
        a.resolved = Some(Resolution {
            option_key: pr_card::DISCARD.into(),
            at: kiln_core::time::OffsetDateTime::UNIX_EPOCH,
            text: Some(pr_card::CLOSED.into()),
        });
        let found: Vec<_> = pulls_of(&[a, card("b")])
            .into_iter()
            .map(|(pull, _, id)| (id, pull.state))
            .collect();
        assert_eq!(found, [("b".to_owned(), PullState::Open)]);
    }

    #[test]
    fn a_chevron_names_its_ticket() {
        assert_eq!(
            fold_mark(true, "kiln-1.1"),
            (
                "icons/chevron-right.svg",
                "Unfold",
                "Unfold kiln-1.1".to_owned()
            )
        );
        assert_eq!(
            fold_mark(false, "kiln-1"),
            ("icons/chevron-down.svg", "Fold", "Fold kiln-1".to_owned())
        );
    }

    #[test]
    fn every_status_has_its_own_embedded_icon() {
        use gpui::AssetSource;

        let mut node = Node {
            id: TicketId::parse("kiln-1").unwrap(),
            title: String::new(),
            status: Status::NotStarted,
            blockers: Vec::new(),
            pull: None,
            in_cycle: false,
        };
        let mut seen = HashSet::new();
        let mut check = |node: &Node| {
            assert!(Assets.load(icon(node)).unwrap().is_some(), "{}", icon(node));
            assert!(seen.insert((icon(node), word(node))));
        };
        for status in [
            Status::NotStarted,
            Status::Working,
            Status::NeedsYou,
            Status::Review,
            Status::Failed,
            Status::Done,
        ] {
            node.status = status;
            check(&node);
        }
        node.status = Status::NotStarted;
        node.blockers = vec![TicketId::parse("kiln-2").unwrap()];
        check(&node);
    }
}
