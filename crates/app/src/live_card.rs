//! The **Sessions** view of the card panel: a live card per agent Session ([`kiln_core::live`]).
//! Cards are composed from the poll's records and digests. What the poll does not give (the
//! files an open card changed, and the logs of ended Sessions) is read off the UI thread, one
//! read at a time, and only while the view is showing.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Entity, FocusHandle, IntoElement, Render,
    SharedString, Subscription, Window, div, prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{ActiveTheme, Disableable as _, Icon, IconName, Sizable as _, Theme};
use kiln_core::Workspace;
use kiln_core::activity::context_for;
use kiln_core::clock::{self, Clock};
use kiln_core::digest::{Digest, DigestTracker};
use kiln_core::fresh;
use kiln_core::index::Index;
use kiln_core::layout::DiffTarget;
use kiln_core::live::{CardState, ChangedCache, ChangedFile, LiveCard, PlanState};
use kiln_core::page_shots::Comparison;
use kiln_core::session::{SessionRecord, SessionState};
use kiln_core::time::OffsetDateTime;
use kiln_core::windows::WindowId;

use crate::cards_panel::{image_width, markdown, quiet, scrolling};
use crate::chips;
use crate::motion::{expand, wipe_in};
use crate::terminal_area::{Offer, TerminalArea};
use crate::ticker::{bar_content, button_height};
use crate::tokens::{HIT_TARGET, radius, space, text};
use crate::usage_line::{Subject, usage_line};
use crate::{checks_panel, image_view, page_shots_view, warnings_model};

/// "Continue fresh" and the button that closes it, shown at the context meter in the status bar
/// (`place` `"bar"`) and on a Session card.
pub(crate) fn fresh_suggestion(
    place: &str,
    session: &str,
    offer: Offer,
    area: &Entity<TerminalArea>,
    window: WindowId,
    compact: bool,
    bar: Option<u32>,
) -> Div {
    let (go, of) = (area.clone(), session.to_owned());
    let (close, closing) = (area.clone(), session.to_owned());
    let why = SharedString::from(fresh::tooltip(offer.tokens));
    let height = bar.map_or(HIT_TARGET, button_height);
    let button = Button::new(SharedString::from(format!("fresh-{place}-{session}")))
        .ghost()
        .small()
        .h(height);
    let button = if compact {
        let icon = Icon::empty().path("icons/rotate-cw.svg");
        let button = button.w(height).accessibility_label(FRESH_LABEL);
        match bar {
            Some(size) => button.px_0().child(bar_content(size, Some(icon), None)),
            None => button.icon(icon),
        }
    } else {
        match bar {
            Some(size) => button
                .child(bar_content(size, None, Some(FRESH_LABEL.into())))
                .accessibility_label(FRESH_LABEL),
            None => button.label(FRESH_LABEL),
        }
    };
    let dismiss = Button::new(SharedString::from(format!("fresh-close-{place}-{session}")))
        .ghost()
        .xsmall()
        .h(height)
        .w(height);
    let dismiss = match bar {
        Some(size) => {
            dismiss
                .px_0()
                .child(bar_content(size, Some(Icon::new(IconName::Close)), None))
        }
        None => dismiss.icon(IconName::Close),
    };
    let content = div()
        .flex()
        .items_center()
        .child(button.tooltip(why).on_click(move |_, _, cx| {
            cx.stop_propagation();
            go.update(cx, |a, acx| a.continue_fresh(window, &of, acx));
        }))
        .child(dismiss.tooltip("Not now").on_click(move |_, _, cx| {
            cx.stop_propagation();
            close.update(cx, |a, acx| a.close_fresh(&closing, acx));
        }));
    div().flex_none().child(wipe_in(
        SharedString::from(format!("fresh-wipe-{place}-{session}")),
        content,
    ))
}

pub(crate) const FRESH_LABEL: &str = "Continue fresh";

/// How long an ended Session keeps its card.
const ENDED_KEPT: Duration = Duration::from_secs(86_400);
/// How often a showing view asks for what the poll does not give.
const EVERY: Duration = Duration::from_secs(2);
/// Rows of the plan and of the changed files before they fold.
pub const FOLD_AFTER: usize = 5;
/// Tallest the text of a permission gets before it scrolls.
const PERMISSION_HEIGHT: f32 = 120.0;

/// Running, or ended lately enough to be [`listed`].
pub fn may_have_card(record: &SessionRecord, now: OffsetDateTime) -> bool {
    record.state != SessionState::Ended || record.ended_at.is_some_and(|at| now - at <= ENDED_KEPT)
}

/// The Sessions that have a card: running ones of this process first, by `number`, then those
/// that ended in the last 24 hours, the latest first. The one `asked` for comes before them all,
/// however long ago it ended.
pub fn listed<'a>(
    records: &'a [SessionRecord],
    workspace: &str,
    own_pid: u32,
    now: OffsetDateTime,
    number: impl Fn(&str) -> Option<u32>,
    asked: Option<&str>,
) -> Vec<&'a SessionRecord> {
    let mut running = Vec::new();
    let mut ended = Vec::new();
    for r in records.iter().filter(|r| r.workspace == workspace) {
        if r.state == SessionState::Ended {
            if r.ended_at.is_some_and(|at| now - at <= ENDED_KEPT) {
                ended.push(r);
            }
        } else if r.pid.is_none_or(|p| p == own_pid) {
            running.push(r);
        }
    }
    running.sort_by_key(|r| (number(&r.id).unwrap_or(u32::MAX), r.started_at));
    ended.sort_by_key(|r| std::cmp::Reverse(r.ended_at));
    running.append(&mut ended);
    if let Some(found) = records
        .iter()
        .find(|r| r.workspace == workspace && Some(r.id.as_str()) == asked)
    {
        running.retain(|r| r.id != found.id);
        running.insert(0, found);
    }
    running
}

/// The order on screen: `fresh`, or, while `hold`, the cards of `shown` where they were with the
/// new ones after them.
pub fn held_order(shown: &[String], fresh: Vec<String>, hold: bool) -> Vec<String> {
    if !hold {
        return fresh;
    }
    let mut order: Vec<String> = shown
        .iter()
        .filter(|id| fresh.contains(id))
        .cloned()
        .collect();
    order.extend(fresh.into_iter().filter(|id| !shown.contains(id)));
    order
}

fn state_word(card: &LiveCard) -> &'static str {
    use kiln_core::live::CardState;
    match card.state {
        CardState::Starting => "Starting",
        CardState::Working => "Working",
        CardState::Waiting => "Waiting",
        CardState::Idle => "Idle",
        CardState::Ended => "Ended",
    }
}

/// "Session 2 · TIX-1 · Waiting"; a Scratch Session has no middle part.
pub fn header(name: &str, ticket: Option<&str>, card: &LiveCard) -> String {
    let mut parts = vec![format!("Session {name}")];
    parts.extend(ticket.map(str::to_owned));
    parts.push(state_word(card).to_owned());
    parts.join(" \u{b7} ")
}

/// What the agent is doing now, with its sub-agents' calls counted.
pub fn doing_line(card: &LiveCard) -> Option<String> {
    let doing = card.live.doing.as_ref()?;
    let n = doing.subagent_calls;
    match &doing.text {
        Some(text) if n > 0 => Some(format!("{text} and {n} in sub-agents")),
        Some(text) => Some(text.clone()),
        None => (n > 0).then(|| format!("{n} in sub-agents")),
    }
}

/// The one line of a closed card: permission, else doing, else finished.
pub fn one_line(card: &LiveCard) -> Option<String> {
    let first = |text: &str| {
        text.lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(str::to_owned)
    };
    if let Some(p) = &card.live.permission {
        let text = first(&p.text).unwrap_or_default();
        return Some(format!("Permission: {} {text}", p.tool));
    }
    doing_line(card).or_else(|| card.live.finished.as_deref().and_then(first))
}

/// How long `record` has been in its phase and how full its context is, as of the last poll.
///
/// At `let context = area`: A cleared conversation's last reading is the old one's.
pub fn vitals_of(area: &TerminalArea, record: &SessionRecord) -> (Option<Clock>, Option<u32>) {
    let attention = area.attention().get(&record.id);
    let clock = attention.and_then(|a| clock::of_record(record, a));
    let context = area
        .usage()
        .statuses
        .get(&record.id)
        .filter(|_| !attention.is_some_and(|a| a.cleared))
        .and_then(|s| s.context_percentage);
    (clock, context)
}

/// "working 12 min · context 41%"; what is not known is left out.
pub fn vitals_line(
    clock: Option<Clock>,
    context: Option<u32>,
    now: OffsetDateTime,
) -> Option<String> {
    let mut parts: Vec<String> = clock.map(|c| clock::text(c, now)).into_iter().collect();
    parts.extend(context.map(|p| format!("context {p}%")));
    (!parts.is_empty()).then(|| parts.join(" \u{b7} "))
}

/// The right end of a card's header: quiet words, whatever the phase.
fn vitals_view(line: String, theme: &Theme) -> gpui::Div {
    div()
        .flex_none()
        .flex()
        .flex_col()
        .items_end()
        .gap(space::XS)
        .text_size(text::CAPTION)
        .text_color(theme.muted_foreground)
        .child(SharedString::from(line))
}

/// A card with everything it is drawn from.
struct Shown {
    card: LiveCard,
    header: String,
    binding: kiln_core::session::Binding,
    terminal: Option<kiln_core::terminal::TerminalId>,
}

struct Job {
    ws: Workspace,
    dirs: kiln_core::Dirs,
    /// Ended Sessions whose log is not read yet.
    ended: Vec<SessionRecord>,
    /// The open card's Session and what it touched, when its files are due.
    files: Option<(SessionRecord, Vec<kiln_core::warnings::Touched>)>,
    /// The open card's Session, when its pages are due.
    pages: Option<SessionRecord>,
    cache: ChangedCache,
}

struct Done {
    cache: ChangedCache,
    ended: Vec<(String, Digest)>,
    files: Option<(String, Vec<ChangedFile>)>,
    pages: Option<(String, Vec<Comparison>)>,
    failed: bool,
}

impl Job {
    fn run(mut self) -> Done {
        let index = Index::open(&self.ws, &self.dirs);
        let failed = index.is_err();
        let (mut ended, mut files) = (Vec::new(), None);
        let mut pages = None;
        if let Ok(index) = index {
            let entries = self.ws.checks().0;
            for record in &self.ended {
                let root = context_for(&index, record).root;
                let mut tracker = DigestTracker::new(&root, entries.clone());
                let log = self.dirs.events_dir().join(format!("{}.jsonl", record.id));
                let digest = tracker.refresh(&log).map(|()| tracker.digest());
                ended.push((record.id.clone(), digest.unwrap_or_default()));
            }
            if let Some((record, touched)) = &self.files {
                let touched = ended
                    .iter()
                    .find(|(id, _)| *id == record.id)
                    .map_or(touched.as_slice(), |(_, d)| d.touched.as_slice());
                let read = self.cache.files(&index, record, touched, Instant::now());
                files = Some((record.id.clone(), read.to_vec()));
            }
            if let Some(record) = &self.pages {
                let read = page_shots_view::read(&index, &self.dirs, record);
                pages = Some((record.id.clone(), read));
            }
        }
        Done {
            cache: self.cache,
            ended,
            files,
            pages,
            failed,
        }
    }
}

/// The view. It costs nothing while it is not showing.
pub struct LivePanel {
    area: Entity<TerminalArea>,
    window: WindowId,
    /// The card asked for; the first one is open when it is not listed.
    open: Option<String>,
    /// The Sessions view is the panel's view.
    active: bool,
    ticking: bool,
    /// The order on screen.
    shown: Vec<String>,
    /// The card that takes the keyboard when it is next drawn.
    focus_next: Option<String>,
    focus: HashMap<String, FocusHandle>,
    /// The lists unfolded past [`FOLD_AFTER`], by Session and list.
    unfolded: HashSet<(String, &'static str)>,
    ended: HashMap<String, Digest>,
    files: HashMap<String, Vec<ChangedFile>>,
    pages: HashMap<String, Vec<Comparison>>,
    /// The Session whose pages were last read, and [`TerminalArea::page_shots_kept`] then.
    pages_read: Option<(String, u64)>,
    /// The pages whose pictures are grown, by [`page_shots_view::key`].
    grown: HashSet<String>,
    /// The Session whose pictures were last drawn.
    pictured: Option<String>,
    /// What the Retro button got for a Session; `None` while it reads.
    retro: HashMap<String, Option<String>>,
    /// `None` while a read is running, so that there is one at a time.
    cache: Option<ChangedCache>,
    /// Where each Session's "Continue fresh" line was last painted.
    #[cfg(test)]
    pub(crate) painted:
        std::rc::Rc<std::cell::RefCell<HashMap<SharedString, gpui::Bounds<gpui::Pixels>>>>,
    _sub: Subscription,
}

impl LivePanel {
    pub fn new(area: Entity<TerminalArea>, window: WindowId, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&area, |this, _, cx| {
            if this.showing(cx) {
                this.refresh(cx);
                cx.notify();
            } else {
                this.release_pictures(None, cx);
            }
        });
        Self {
            area,
            window,
            open: None,
            active: false,
            ticking: false,
            shown: Vec::new(),
            focus_next: None,
            focus: HashMap::new(),
            unfolded: HashSet::new(),
            ended: HashMap::new(),
            files: HashMap::new(),
            pages: HashMap::new(),
            pages_read: None,
            grown: HashSet::new(),
            pictured: None,
            retro: HashMap::new(),
            cache: Some(ChangedCache::default()),
            #[cfg(test)]
            painted: Default::default(),
            _sub: sub,
        }
    }

    fn showing(&self, cx: &App) -> bool {
        let a = self.area.read(cx);
        self.active && a.cards_open() && a.cards_window() == self.window
    }

    /// The panel shows this view, or another one.
    ///
    /// At `cx.notify();`: The clocks move on without new events.
    pub fn set_active(&mut self, on: bool, cx: &mut Context<Self>) {
        self.active = on;
        if !on {
            self.shown.clear();
            self.pages_read = None;
            self.release_pictures(None, cx);
            let window = self.window;
            self.area.update(cx, |a, _| a.show_usage_card(window, None));
            return;
        }
        self.refresh(cx);
        if !std::mem::replace(&mut self.ticking, true) {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(EVERY).await;
                    let go = this.update(cx, |this, cx| {
                        let go = this.showing(cx);
                        if go {
                            this.refresh(cx);
                            cx.notify();
                        }
                        this.ticking = go;
                        go
                    });
                    if !go.unwrap_or(false) {
                        break;
                    }
                }
            })
            .detach();
        }
        cx.notify();
    }

    pub fn open_session(&mut self, session: String, cx: &mut Context<Self>) {
        self.open = Some(session);
        self.refresh(cx);
        cx.notify();
    }

    /// [`Self::open_session`] for one that was searched for: it leads the list and has the
    /// keyboard.
    pub fn ask(&mut self, session: String, cx: &mut Context<Self>) {
        self.shown.clear();
        self.focus_next = Some(session.clone());
        self.open_session(session, cx);
    }

    /// The Session whose card is open.
    pub fn opened(&self, cx: &App) -> Option<String> {
        let listed = self.area.read(cx).session_card_records();
        self.opened_among(listed.iter().map(|r| r.id.as_str()))
    }

    fn opened_among<'a>(
        &self,
        mut listed: impl Iterator<Item = &'a str> + Clone,
    ) -> Option<String> {
        let first = listed.clone().next();
        self.open
            .as_deref()
            .filter(|open| listed.any(|id| id == *open))
            .or(first)
            .map(str::to_owned)
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.cache.is_none() {
            return;
        }
        let area = self.area.read(cx);
        let Some(ws) = area.workspace() else { return };
        let records = area.session_card_records();
        let open = self.opened_among(records.iter().map(|r| r.id.as_str()));
        let ended: Vec<SessionRecord> = records
            .iter()
            .filter(|r| r.state == SessionState::Ended && !self.ended.contains_key(&r.id))
            .map(|r| (*r).clone())
            .collect();
        let files = records
            .iter()
            .find(|r| Some(&r.id) == open.as_ref())
            .filter(|r| {
                let over = r.state == SessionState::Ended;
                self.cache
                    .as_ref()
                    .is_some_and(|c| c.is_due(&r.id, over, Instant::now()))
            })
            .map(|r| {
                let digest = area.digests().get(&r.id).or_else(|| self.ended.get(&r.id));
                let touched = digest.map(|d| d.touched.clone());
                ((*r).clone(), touched.unwrap_or_default())
            });
        let kept = area.page_shots_kept();
        let pages = records
            .iter()
            .find(|r| Some(&r.id) == open.as_ref())
            .filter(|r| {
                let read = self.pages_read.as_ref();
                read.is_none_or(|(id, then)| *id != r.id || *then != kept)
            })
            .map(|r| (*r).clone());
        if ended.is_empty() && files.is_none() && pages.is_none() {
            return;
        }
        let dirs = area.dirs().clone();
        let ws = ws.clone();
        let Some(cache) = self.cache.take() else {
            return;
        };
        let job = Job {
            ws,
            dirs,
            ended,
            files,
            pages,
            cache,
        };
        if let Some(record) = &job.pages {
            self.pages_read = Some((record.id.clone(), kept));
        }
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(async move { job.run() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.cache = Some(done.cache);
                this.ended.extend(done.ended);
                this.files.extend(done.files);
                this.pages.extend(done.pages);
                cx.notify();
                if !done.failed && this.showing(cx) {
                    this.refresh(cx);
                }
            });
        })
        .detach();
    }

    fn cards(&self, cx: &App) -> Vec<Shown> {
        let a = self.area.read(cx);
        let tickets = a.tickets_enabled();
        a.session_card_records()
            .into_iter()
            .map(|record| {
                let none = Digest::default();
                let digest = a
                    .digests()
                    .get(&record.id)
                    .or_else(|| self.ended.get(&record.id))
                    .unwrap_or(&none);
                let files = self.files.get(&record.id).cloned().unwrap_or_default();
                let mut card = LiveCard::new(record, digest, files);
                (card.clock, card.context_percentage) = vitals_of(a, record);
                let binding = chips::shown_binding(&record.binding, tickets);
                let header = header(&a.session_name(&record.id), binding.id(), &card);
                let terminal = (record.state != SessionState::Ended)
                    .then(|| a.session_terminal(&record.id).map(|(_, t)| t))
                    .flatten();
                Shown {
                    card,
                    header,
                    binding: record.binding.clone(),
                    terminal,
                }
            })
            .collect()
    }

    /// Each card's header line, in the order on screen (tests).
    #[cfg(test)]
    pub fn headers(&self, cx: &App) -> Vec<String> {
        let cards = self.cards(cx);
        self.shown
            .iter()
            .filter_map(|id| cards.iter().find(|c| c.card.session == *id))
            .map(|c| c.header.clone())
            .collect()
    }

    /// The open card (tests).
    #[cfg(test)]
    pub fn open_card(&self, cx: &App) -> Option<LiveCard> {
        let open = self.opened(cx)?;
        self.cards(cx)
            .into_iter()
            .map(|c| c.card)
            .find(|c| c.session == open)
    }

    /// Grows the pictures of the page [`page_shots_view::key`] names, or shrinks them again.
    pub fn toggle_page(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.grown.remove(key) {
            self.grown.insert(key.to_owned());
        }
        cx.notify();
    }

    /// Unfolds or folds the pages past [`FOLD_AFTER`] (tests).
    #[cfg(test)]
    pub fn toggle_pages_fold(&mut self, session: &str, cx: &mut Context<Self>) {
        let key = (session.to_owned(), "pages");
        if !self.unfolded.remove(&key) {
            self.unfolded.insert(key);
        }
        cx.notify();
    }

    /// Drops the decoded pictures of every Session's pages but `keep`'s.
    fn release_pictures(&mut self, keep: Option<&str>, cx: &mut App) {
        if self.pictured.as_deref() == keep {
            return;
        }
        let old = std::mem::replace(&mut self.pictured, keep.map(str::to_owned));
        let pages = old.and_then(|s| self.pages.get(&s));
        for page in pages.into_iter().flatten() {
            let shots = page.before.iter().chain([&page.after]);
            shots.for_each(|shot| image_view::release(&shot.path, cx));
        }
    }

    /// The pages read for a Session's card (tests).
    #[cfg(test)]
    pub fn page_keys(&self, session: &str) -> Vec<String> {
        let pages = self.pages.get(session).into_iter().flatten();
        pages.map(|p| page_shots_view::key(session, p)).collect()
    }

    /// The Retro button: reads one ended Session off the UI thread.
    pub fn read_retro(&mut self, session: String, cx: &mut Context<Self>) {
        let Some((ws, settings, dirs)) = self.area.read(cx).brief_context() else {
            return;
        };
        self.retro.insert(session.clone(), None);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let id = session.clone();
            let read = cx
                .background_executor()
                .spawn(async move { crate::retro_view::read_one(&ws, &dirs, &settings, &id) })
                .await;
            let said = match read {
                Ok(record) => match record.difficulty {
                    Some(d) => format!("Retro read it: difficulty {d:.1}."),
                    None => "Retro read it, but the answer could not be used.".to_owned(),
                },
                Err(e) => e,
            };
            let _ = this.update(cx, |this, cx| {
                this.retro.insert(session, Some(said));
                cx.notify();
            });
        })
        .detach();
    }

    fn open_diff(&mut self, session: &str, file: &str, cx: &mut Context<Self>) {
        let target = DiffTarget::session(session, file);
        self.area.update(cx, |a, acx| {
            a.open_diff_tab(target, acx);
            a.set_cards_open(false, acx);
        });
    }

    fn closed_card(
        &self,
        shown: &Shown,
        focus: &FocusHandle,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let id = shown.card.session.clone();
        let hover = theme.border;
        card_box(&id, focus, &theme)
            .cursor_pointer()
            .hover(move |d| d.border_color(hover))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.open_session(id.clone(), cx);
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(space::SM)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(text::SMALL)
                            .child(SharedString::from(shown.header.clone())),
                    )
                    .children(
                        vitals_line(shown.card.clock, None, OffsetDateTime::now_utc())
                            .map(|line| vitals_view(line, &theme)),
                    ),
            )
            .children(one_line(&shown.card).map(|line| {
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(text::CAPTION)
                    .text_color(theme.muted_foreground)
                    .child(SharedString::from(line))
            }))
            .children(self.fresh_line(&shown.card.session, cx))
            .into_any_element()
    }

    /// The suggestion on a card, or where its Session went on.
    fn fresh_line(&self, session: &str, cx: &App) -> Option<Div> {
        let a = self.area.read(cx);
        if let Some(offer) = a.fresh_offer(session) {
            let line =
                fresh_suggestion("card", session, offer, &self.area, self.window, false, None);
            #[cfg(test)]
            let line = line.relative().child(crate::ticker::measure(
                &self.painted,
                SharedString::from(session.to_owned()),
            ));
            return Some(line);
        }
        a.continued_label(session).map(|label| {
            div()
                .text_size(text::CAPTION)
                .text_color(cx.theme().muted_foreground)
                .child(SharedString::from(label))
        })
    }

    /// At `let ticket = chips::shown_binding(&shown.binding, …`: The Session's own tokens, then its
    /// Ticket's.
    ///
    /// At `let pictures = n < FOLD_AFTER || unfolded;`: A folded row would be decoded though nobody
    /// sees it.
    fn open_card_view(
        &self,
        shown: &Shown,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let card = &shown.card;
        let id = &card.session;
        let live = &card.live;
        let mut head = div().flex().items_center().gap(space::SM).child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(text::BODY)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(SharedString::from(shown.header.clone())),
        );
        let now = OffsetDateTime::now_utc();
        if let Some(line) = vitals_line(card.clock, card.context_percentage, now) {
            head = head.child(
                vitals_view(line, &theme).children(
                    card.context_percentage
                        .map(|p| crate::ticker::meter_bar(p, 36.0, 6.0, &theme)),
                ),
            );
        }
        if let Some(terminal) = shown.terminal {
            let area = self.area.clone();
            head = head.child(
                Button::new(SharedString::from(format!("live-go-{id}")))
                    .small()
                    .h(HIT_TARGET)
                    .label("Go to terminal")
                    .on_click(move |_, _, cx| {
                        area.update(cx, |a, acx| {
                            a.activate(terminal, acx);
                            a.set_cards_open(false, acx);
                        });
                    }),
            );
        }
        let mut body = card_box(id, focus, &theme)
            .child(head)
            .children(self.fresh_line(id, cx));
        let ticket = chips::shown_binding(&shown.binding, self.area.read(cx).tickets_enabled())
            .id()
            .map(str::to_owned);
        let own = (Subject::Session(id.clone()), None, "usage-own");
        let of_ticket = ticket
            .as_deref()
            .map(|t| (Subject::Ticket(t.to_owned()), Some(t), "usage-ticket"));
        for (subject, prefix, part) in std::iter::once(own).chain(of_ticket) {
            let Some(total) = self.area.read(cx).usage_totals().get(&subject).cloned() else {
                continue;
            };
            let key = (id.clone(), part);
            let grown = self.unfolded.contains(&key);
            let toggle = cx.listener(move |this, _: &ClickEvent, _, cx| {
                if !this.unfolded.remove(&key) {
                    this.unfolded.insert(key.clone());
                }
                cx.notify();
            });
            body = body.child(usage_line(
                &format!("live-{part}-{id}"),
                &subject,
                &total,
                prefix,
                grown,
                toggle,
                window,
                cx,
            ));
        }

        if let Some(p) = &live.permission {
            let who = if p.subagent { " (sub-agent)" } else { "" };
            let words = SharedString::from(p.text.clone());
            body = body.child(revealed(
                id,
                "permission",
                &p.text,
                section(&format!("Permission: {}{who}", p.tool), &theme).child(
                    div()
                        .max_h(px(PERMISSION_HEIGHT))
                        .flex()
                        .flex_col()
                        .p(space::SM)
                        .rounded(radius::MD)
                        .border_1()
                        .border_color(theme.warning)
                        .font_family(theme.mono_font_family.clone())
                        .text_size(text::CAPTION)
                        .child(div().flex_none().child(words))
                        .overflow_y_scrollbar(),
                ),
            ));
        }
        let area = self.area.read(cx);
        let hidden = area.hidden_warnings();
        let warnings: Vec<String> = warnings_model::merged(card.warnings.iter().collect())
            .into_iter()
            .filter(|w| !hidden.hides(&w.words))
            .map(|w| w.text(|other| area.session_name(other)))
            .collect();
        if !warnings.is_empty() {
            let all = warnings.join("\n");
            body = body.child(revealed(
                id,
                "warnings",
                &all,
                section("Warnings", &theme).children(warnings.into_iter().map(|w| {
                    div()
                        .text_size(text::CAPTION)
                        .text_color(theme.warning)
                        .child(SharedString::from(w))
                })),
            ));
        }
        if let Some(asked) = &live.asked {
            body = body.child(revealed(
                id,
                "asked",
                asked,
                section("Asked", &theme).child(plain(asked)),
            ));
        }
        if let Some(finished) = &live.finished {
            body = body.child(revealed(
                id,
                "finished",
                finished,
                section("Finished", &theme).child(markdown(
                    finished,
                    &format!("live-{id}"),
                    &theme,
                )),
            ));
        } else {
            if !live.why.is_empty() {
                let all = live.why.join("\n");
                body = body.child(revealed(
                    id,
                    "why",
                    &all,
                    section("Why", &theme).children(live.why.iter().map(|w| plain(w))),
                ));
            }
            if let Some(doing) = doing_line(card) {
                body = body.child(revealed(
                    id,
                    "doing",
                    &doing,
                    section("Doing", &theme).child(plain(&doing)),
                ));
            }
        }
        if !live.plan.is_empty() {
            let rows: Vec<AnyElement> = live
                .plan
                .iter()
                .map(|item| {
                    let mark = match item.state {
                        PlanState::Pending => "To do",
                        PlanState::InProgress => "Now",
                        PlanState::Done => "Done",
                    };
                    div()
                        .flex()
                        .gap(space::SM)
                        .text_size(text::SMALL)
                        .child(
                            div()
                                .flex_none()
                                .w(px(40.0))
                                .text_color(theme.muted_foreground)
                                .child(mark),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(SharedString::from(item.text.clone())),
                        )
                        .into_any_element()
                })
                .collect();
            let plan = section("Plan", &theme);
            body = body.child(self.folded(plan, id, "plan", rows, window, cx));
        }
        if !card.changed.is_empty() {
            let rows: Vec<AnyElement> = card
                .changed
                .iter()
                .map(|f| self.file_row(id, f, &theme, cx))
                .collect();
            let changed = section("Changed", &theme);
            body = body.child(self.folded(changed, id, "changed", rows, window, cx));
        }
        let pages = self.pages.get(id).cloned().unwrap_or_default();
        if !pages.is_empty() {
            let full = f32::from(image_width());
            let unfolded = self.unfolded.contains(&(id.clone(), "pages"));
            let rows: Vec<AnyElement> = pages
                .iter()
                .enumerate()
                .map(|(n, page)| {
                    let pictures = n < FOLD_AFTER || unfolded;
                    let key = page_shots_view::key(id, page);
                    let grown = self.grown.contains(&key);
                    let sized = pages.iter().filter(|p| p.url == page.url).count() > 1;
                    let toggled = key.clone();
                    let toggle = cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.toggle_page(&toggled, cx);
                    });
                    let shown = page_shots_view::Shown {
                        sized,
                        grown,
                        pictures,
                        full,
                    };
                    page_shots_view::page(&key, page, shown, toggle, window, cx)
                })
                .collect();
            body = body.child(self.folded(section("Pages", &theme), id, "pages", rows, window, cx));
        }
        if !card.checks.is_empty() {
            body = body.child(
                section("Checks", &theme).children(card.checks.iter().map(|run| {
                    div()
                        .text_size(text::SMALL)
                        .child(SharedString::from(format!(
                            "{} \u{b7} {}",
                            checks_panel::result_text(run),
                            run.scope
                        )))
                })),
            );
        }
        if card.state == CardState::Ended {
            let session = id.clone();
            let reading = matches!(self.retro.get(id), Some(None));
            body = body.child(
                div().flex().child(
                    Button::new(SharedString::from(format!("live-retro-{id}")))
                        .small()
                        .h(HIT_TARGET)
                        .label(if reading { "Reading\u{2026}" } else { "Retro" })
                        .disabled(reading)
                        .tooltip("Read this Session now; Haiku gets excerpts of it")
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.read_retro(session.clone(), cx);
                        })),
                ),
            );
        }
        if let Some(Some(said)) = self.retro.get(id) {
            body = body.child(revealed(id, "retro", said, plain(said)));
        }
        body.into_any_element()
    }

    fn file_row(
        &self,
        session: &str,
        file: &ChangedFile,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let counts = match (file.added, file.removed) {
            (Some(a), Some(r)) => format!("+{a} \u{2212}{r}"),
            _ => "binary".to_owned(),
        };
        let area = self.area.read(cx);
        let names: Vec<String> = file.others.iter().map(|o| area.session_name(o)).collect();
        let also = (!names.is_empty()).then(|| format!("also Session {}", names.join(", ")));
        let (session, path) = (session.to_owned(), file.path.clone());
        div()
            .flex()
            .items_center()
            .gap(space::SM)
            .text_size(text::CAPTION)
            .child(
                Button::new(SharedString::from(format!("live-file-{session}-{path}")))
                    .ghost()
                    .xsmall()
                    .h(HIT_TARGET)
                    .label(path.clone())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.open_diff(&session, &path, cx);
                    })),
            )
            .child(div().flex_none().child(counts))
            .children(also.map(|a| div().text_color(theme.muted_foreground).child(a)))
            .into_any_element()
    }

    /// `rows` under `section`, those past [`FOLD_AFTER`] behind a button.
    fn folded(
        &self,
        section: gpui::Div,
        session: &str,
        list: &'static str,
        mut rows: Vec<AnyElement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        if rows.len() <= FOLD_AFTER {
            return section.children(rows);
        }
        let rest = rows.split_off(FOLD_AFTER);
        let key = (session.to_owned(), list);
        let open = self.unfolded.contains(&key);
        let label = if open {
            "Show less".to_owned()
        } else {
            format!("Show {} more", rest.len())
        };
        let rest = expand(
            SharedString::from(format!("live-{list}-{session}")),
            open,
            div().flex().flex_col().gap(space::XS).children(rest),
            window,
            cx,
        );
        section.children(rows).child(rest).child(
            div().flex().child(
                Button::new(SharedString::from(format!("live-fold-{list}-{session}")))
                    .ghost()
                    .xsmall()
                    .h(HIT_TARGET)
                    .label(label)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if !this.unfolded.remove(&key) {
                            this.unfolded.insert(key.clone());
                        }
                        cx.notify();
                    })),
            ),
        )
    }
}

fn card_box(id: &str, focus: &FocusHandle, theme: &Theme) -> gpui::Stateful<gpui::Div> {
    let ring = theme.primary;
    div()
        .id(SharedString::from(format!("live-{id}")))
        .track_focus(focus)
        .flex()
        .flex_none()
        .flex_col()
        .gap(space::SM)
        .p(space::LG)
        .rounded(radius::LG)
        .border_1()
        .border_color(theme.border)
        .focus_visible(move |d| d.border_color(ring))
        .bg(theme.popover)
}

fn section(label: &str, theme: &Theme) -> gpui::Div {
    div().flex().flex_col().gap(space::XS).child(
        div()
            .text_size(text::CAPTION)
            .text_color(theme.muted_foreground)
            .child(SharedString::from(label.to_owned())),
    )
}

fn plain(words: &str) -> gpui::Div {
    div()
        .text_size(text::SMALL)
        .child(SharedString::from(words.to_owned()))
}

/// New text is uncovered by a mask: it is laid out at full size at once, so nothing moves twice.
fn revealed(session: &str, part: &str, words: &str, child: gpui::Div) -> impl IntoElement + use<> {
    let mut hasher = DefaultHasher::new();
    words.hash(&mut hasher);
    let id = format!("live-new-{session}-{part}-{:x}", hasher.finish());
    wipe_in(SharedString::from(id), child)
}

impl Render for LivePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut cards = self.cards(cx);
        for c in &cards {
            self.focus
                .entry(c.card.session.clone())
                .or_insert_with(|| cx.focus_handle().tab_stop(true));
        }
        let fresh: Vec<String> = cards.iter().map(|c| c.card.session.clone()).collect();
        self.focus.retain(|id, _| fresh.contains(id));
        let hold = self.focus.values().any(|f| f.contains_focused(window, cx));
        self.shown = held_order(&self.shown, fresh, hold);
        cards.sort_by_key(|c| self.shown.iter().position(|id| *id == c.card.session));
        let open = self.opened_among(self.shown.iter().map(String::as_str));
        if self.open.is_none() {
            self.open.clone_from(&open);
        }
        if let Some(focus) = self.focus_next.as_ref().and_then(|id| self.focus.get(id)) {
            window.focus(&focus.clone(), cx);
            self.focus_next = None;
        }
        self.release_pictures(open.as_deref(), cx);
        let (of, card) = (self.window, open.clone());
        self.area.update(cx, |a, _| a.show_usage_card(of, card));
        let rows: Vec<AnyElement> = cards
            .iter()
            .filter_map(|c| {
                let focus = self.focus.get(&c.card.session)?.clone();
                Some(if Some(&c.card.session) == open.as_ref() {
                    self.open_card_view(c, &focus, window, cx)
                } else {
                    self.closed_card(c, &focus, cx)
                })
            })
            .collect();
        if rows.is_empty() {
            return quiet("No agent Sessions.", &theme);
        }
        scrolling(rows).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kiln_core::session::Binding;

    fn record(id: &str, state: SessionState, ended: Option<u64>) -> SessionRecord {
        SessionRecord {
            id: id.into(),
            state,
            binding: Binding::Scratch,
            workspace: "w".into(),
            cwd: String::new(),
            agent: "claude".into(),
            branch: None,
            terminal: None,
            pid: Some(1),
            started_at: OffsetDateTime::UNIX_EPOCH,
            last_event_at: None,
            ended_at: ended.map(|s| OffsetDateTime::UNIX_EPOCH + Duration::from_secs(s)),
            end_reason: None,
            exit_code: None,
            agent_session: None,
            events: 0,
            subagent_events: 0,
            prompts: 0,
            tools: 0,
            skipped_lines: 0,
            account: None,
        }
    }

    #[test]
    fn running_by_number_then_those_ended_in_the_last_day() {
        let records = [
            record("old", SessionState::Ended, Some(10)),
            record("first-ended", SessionState::Ended, Some(100_000)),
            record("two", SessionState::Running, None),
            record("last-ended", SessionState::Ended, Some(150_000)),
            record("one", SessionState::Running, None),
        ];
        let now = OffsetDateTime::UNIX_EPOCH + Duration::from_secs(160_000);
        let number = |id: &str| match id {
            "one" => Some(1),
            "two" => Some(2),
            _ => None,
        };
        let ids: Vec<&str> = listed(&records, "w", 1, now, number, None)
            .iter()
            .map(|r| r.id.as_str())
            .collect();
        assert_eq!(ids, ["one", "two", "last-ended", "first-ended"]);
        assert!(listed(&records, "other", 1, now, number, None).is_empty());
        let later = now + Duration::from_secs(1_000_000);
        let asked: Vec<&str> = listed(&records, "w", 1, later, number, Some("old"))
            .iter()
            .map(|r| r.id.as_str())
            .collect();
        assert_eq!(asked, ["old", "one", "two"]);
        assert!(listed(&records, "other", 1, later, number, Some("old")).is_empty());
    }

    #[test]
    fn a_held_order_keeps_places_and_adds_at_the_end() {
        let ids = |s: &[&str]| s.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let shown = ids(&["a", "b", "c"]);
        let fresh = ids(&["d", "c", "a"]);
        assert_eq!(
            held_order(&shown, fresh.clone(), true),
            ids(&["a", "c", "d"])
        );
        assert_eq!(held_order(&shown, fresh.clone(), false), fresh);
    }

    #[test]
    fn the_time_and_context_leave_out_what_is_not_known() {
        let now = OffsetDateTime::UNIX_EPOCH + Duration::from_secs(720);
        let clock = Some(Clock {
            phase: clock::Phase::Working,
            since: OffsetDateTime::UNIX_EPOCH,
        });
        assert_eq!(
            vitals_line(clock, Some(41), now).as_deref(),
            Some("working 12 min \u{b7} context 41%")
        );
        assert_eq!(
            vitals_line(clock, None, now).as_deref(),
            Some("working 12 min")
        );
        assert_eq!(
            vitals_line(None, Some(41), now).as_deref(),
            Some("context 41%")
        );
        assert_eq!(vitals_line(None, None, now), None);
    }

    #[test]
    fn header_and_the_one_line() {
        let r = record("s", SessionState::Running, None);
        let mut card = LiveCard::new(&r, &Digest::default(), Vec::new());
        assert_eq!(
            header("2", Some("TIX-1"), &card),
            "Session 2 \u{b7} TIX-1 \u{b7} Working"
        );
        assert_eq!(header("2", None, &card), "Session 2 \u{b7} Working");
        assert_eq!(one_line(&card), None);
        card.live.finished = Some("\nDone.\nMore.".into());
        assert_eq!(one_line(&card).as_deref(), Some("Done."));
        card.live.doing = Some(kiln_core::live::Doing {
            text: Some("Run tests".into()),
            subagent_calls: 2,
        });
        assert_eq!(
            one_line(&card).as_deref(),
            Some("Run tests and 2 in sub-agents")
        );
        card.live.permission = Some(kiln_core::live::Permission {
            tool: "Bash".into(),
            text: "cargo test\n--all".into(),
            subagent: false,
        });
        assert_eq!(
            one_line(&card).as_deref(),
            Some("Permission: Bash cargo test")
        );
    }
}
