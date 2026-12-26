//! The card panel (19.1): the one panel that grows out of a status bar chip. Its views are the
//! chips' contents (Sessions that need you, cards, Tickets awaiting you).
//! [`render_card`] is the reusable card component: Session and
//! Ticket with the age, the title, the answer (or the body from the core markdown block model,
//! condensed), a row per option of a Decision, the folded evidence, one button per option and
//! "Open". A Decision is answered in place: choose a row, add a note, send; or something else,
//! later, decline. Put-aside cards wait under a fold. Keyboard: a card takes focus (Tab), 1 to 3
//! choose, Enter sends (an Info card: picks its primary option), L puts aside, Esc closes an
//! expansion and then the panel; in the text box Ctrl+Enter (Cmd+Enter) sends. A Script
//! card (11.2) draws the whole command, uncondensed and as plain text, and offers "Save Script"
//! only once it does. A pull request card (53.2) has Merge, Chat and Discard: `M` twice (or `M`,
//! Enter) merges, `C` chats; its checks are asked every 30 s while it is drawn.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::usage_line::{Subject, usage_line};
use gpui::{
    Action, AnyElement, App, Bounds, ClickEvent, ClipboardItem, Context, Entity, FocusHandle,
    IntoElement, KeyBinding, Pixels, Point, Render, ScrollHandle, SharedString, Subscription,
    Window, actions, div, prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{InputEvent, InputState};
use gpui_component::scroll::ScrollableElement;
use gpui_component::{ActiveTheme, IconName, Selectable, Sizable, Theme};
use kiln_core::cards::{Card, CardStore, DECISION_META};
use kiln_core::decide::REPLACED;
use kiln_core::pr_card::{self, PrFacts, Seen};
use kiln_core::proposals;
use kiln_core::result_page;
use kiln_core::scripts::card::{self as script, Step};
use kiln_core::terminal::TerminalId;
use kiln_core::time::OffsetDateTime;
use kiln_core::windows::WindowId;

use crate::cards_model::{
    CardFilter, CardView, How, OptionRow, PanelState, PanelTarget, Preview, ProposalView,
    answer_for, card_view, effective_choice, hold_order, is_put_aside, is_save, open_counts,
    shows_session, sightings, successor, visible, with_proposal, with_script, with_session,
};
use crate::live_card::LivePanel;
use crate::motion::{busy_after, pulse, settle, staged};
use crate::retro_view::RetroPanel;
use crate::terminal_area::TerminalArea;
use crate::terminal_view::OpenPath;
use crate::tokens::{HIT_TARGET, radius, space, text};
use crate::ui::Pulses;
use crate::wide_view::{Look, Shot, panel_width};

mod answer;
mod card;
mod copy;
mod evidence;
mod pr;
mod proposal;
mod result;
mod viewer;

pub(crate) use card::markdown;
pub use card::{CardUi, render_card};

actions!(
    kiln_cards,
    [
        CardPrimary,
        CardLater,
        CardEscape,
        CardChat,
        CardCopy,
        CardWide,
        ViewerBack,
        ClosePanel
    ]
);

#[derive(Clone, PartialEq, Eq, Action)]
#[action(namespace = kiln_cards, no_json)]
struct ViewerMove(i32);

/// An arrow or page key on a proposal card: how far its draft moves, in pixels.
#[derive(Clone, PartialEq, Eq, Action)]
#[action(namespace = kiln_cards, no_json)]
struct CardScroll(i32);

/// How far an arrow and a page key move a draft.
const LINE_STEP: i32 = 40;
const PAGE_STEP: i32 = 240;

/// The platform's copy key, for a focused card.
const COPY_KEY: &str = if cfg!(target_os = "macos") {
    "cmd-c"
} else {
    "ctrl-c"
};

/// The config folder "All projects" saves to, in place of the one the environment names (tests).
pub struct UserConfig(pub PathBuf);

impl gpui::Global for UserConfig {}

/// How often the checks of a pull request card on screen are asked.
pub const CHECKS_EVERY: Duration = Duration::from_secs(30);

/// A number key on a card: the row to choose, from 0.
#[derive(Clone, PartialEq, Eq, Action)]
#[action(namespace = kiln_cards, no_json)]
struct CardChoose(usize);

/// Width of the panel; the status bar keeps it inside the window.
pub const PANEL_WIDTH: f32 = 460.0;

const LIST_HEIGHT: f32 = 440.0;

/// The inside of a card: the panel less its padding and border and the card's. An image needs
/// this as a definite width, or GPUI leaves its height at its pixels.
pub(crate) fn image_width() -> gpui::Pixels {
    px(PANEL_WIDTH) - (space::SM + space::LG) * 2.0 - px(4.0)
}

/// Key bindings that apply while the panel or a card in it has focus. `M` is not one of them:
/// a binding cannot tell a held key from a new press, so the card reads it itself. `KilnCardKeys` is on a
/// card only while it has the focus itself, so these never take a key from its text box or from
/// a button in it.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", CardPrimary, Some("KilnCardKeys")),
        KeyBinding::new("1", CardChoose(0), Some("KilnCardKeys")),
        KeyBinding::new("2", CardChoose(1), Some("KilnCardKeys")),
        KeyBinding::new("3", CardChoose(2), Some("KilnCardKeys")),
        KeyBinding::new("l", CardLater, Some("KilnCardKeys")),
        KeyBinding::new("c", CardChat, Some("KilnCardKeys")),
        KeyBinding::new(COPY_KEY, CardCopy, Some("KilnCardKeys")),
        KeyBinding::new("up", CardScroll(-LINE_STEP), Some("KilnCardKeys")),
        KeyBinding::new("down", CardScroll(LINE_STEP), Some("KilnCardKeys")),
        KeyBinding::new("pageup", CardScroll(-PAGE_STEP), Some("KilnCardKeys")),
        KeyBinding::new("pagedown", CardScroll(PAGE_STEP), Some("KilnCardKeys")),
        KeyBinding::new("escape", CardEscape, Some("KilnCard")),
        KeyBinding::new("escape", ClosePanel, Some("KilnPanel")),
        KeyBinding::new("w", CardWide, Some("KilnCardKeys")),
        KeyBinding::new("escape", ViewerBack, Some("KilnViewer")),
        KeyBinding::new("left", ViewerMove(-5), Some("KilnViewer")),
        KeyBinding::new("right", ViewerMove(5), Some("KilnViewer")),
        KeyBinding::new("home", ViewerMove(-100), Some("KilnViewer")),
        KeyBinding::new("end", ViewerMove(100), Some("KilnViewer")),
    ]);
}

/// What a card's buttons and keys ask for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardCmd {
    /// Pick option `key` of card `id`.
    Option {
        id: String,
        key: String,
    },
    /// Choose a row of a Decision card; nothing is sent.
    Choose {
        id: String,
        key: String,
    },
    /// `M` on a pull request card: the first press waits for a second, which merges.
    Merge {
        id: String,
        /// What the card showed, as in the two below.
        seen: Seen,
    },
    /// Enter on a pull request card: merges if `M` was pressed.
    Confirm {
        id: String,
        seen: Seen,
    },
    /// The Merge button.
    MergeShown {
        id: String,
        seen: Seen,
    },
    /// `M`, Enter or Space was let go on a pull request or proposal card.
    Released(&'static str),
    /// Enter or Space went down on a save button.
    Pressed {
        key: &'static str,
        held: bool,
    },
    /// The end of the draft `fingerprint` was on screen.
    Seen {
        id: String,
        fingerprint: u64,
    },
    /// Scroll a proposal card's draft.
    Scroll {
        id: String,
        by: i32,
    },
    /// Save option `key` of the draft the button was drawn with.
    Save {
        id: String,
        key: String,
        fingerprint: u64,
    },
    /// Take back what a saved proposal added.
    Undo(String),
    /// Copy the whole text of card `id`.
    CopyText(String),
    /// Show a mock-up of the evidence in its own window.
    OpenMock(PathBuf),
    /// Open the Session of a pull request card beside the panel.
    Chat(String),
    /// Send the chosen option, with the text as a note.
    Send(String),
    /// Ctrl+Enter in the text box: as [`Self::Send`], or something else when none is chosen.
    SendText(String),
    /// Send the text as the user's own answer.
    Other(String),
    Decline(String),
    /// Put the card aside, or bring it back.
    Later(String),
    /// Show the card's whole body, or condense it again.
    ToggleExpand(String),
    /// Fold the card's evidence out, or away.
    ToggleEvidence(String),
    /// Show a file of the evidence in a File tab, at its line.
    OpenFile {
        path: PathBuf,
        line: Option<u32>,
    },
    /// Show the diff sidebar on the Session of card `id`.
    OpenDiff(String),
    TogglePart {
        id: String,
        index: usize,
    },
    OpenTicket(String),
    SavePage(String),
    Widen(String),
    Press(Shot),
    /// Esc: close the expansion, else the panel.
    Escape(String),
    /// Open the live card of this Session.
    ShowSession(String),
    /// The card's Session number: focus that terminal.
    Focus(TerminalId),
    /// Jump to the card's Session tab or Ticket.
    Open(String),
    /// Send an accepted finding now, without waiting for an idle agent.
    SendNow(String),
    /// Give up on sending an accepted finding.
    CancelDelivery(String),
}

/// Handler type of [`render_card`]: one entry point for everything a card can ask for.
pub type CardHandler<V> = fn(&mut V, CardCmd, &mut Window, &mut Context<V>);

/// The panel: a tab per view that has something, then the view.
pub struct CardsPanel {
    area: Entity<TerminalArea>,
    window: WindowId,
    retro: Entity<RetroPanel>,
    live: Entity<LivePanel>,
    view: PanelTarget,
    /// The chip the panel grew from, when it grew from one.
    origin: Option<&'static str>,
    /// Where the element of a [`SESSION_BAR`] panel was pressed, in window coordinates.
    pressed_at: Option<Point<Pixels>>,
    state: PanelState,
    /// The card order on screen, kept while a card has the focus.
    shown: Vec<String>,
    card_focus: HashMap<String, FocusHandle>,
    focus: FocusHandle,
    /// What had focus before the panel opened; Esc gives it back.
    prior: Option<FocusHandle>,
    /// Take the keyboard at the next render (the panel just opened).
    focus_first: bool,
    /// A card that was asked for: it leads the list and takes the keyboard at the next draw.
    asked: Option<String>,
    was_open: bool,
    pulses: Pulses,
    /// The text box of each open agent card, kept while the panel is closed; never saved.
    notes: HashMap<String, (Entity<InputState>, Subscription)>,
    /// Typed text whose card was answered or replaced elsewhere, until dismissed.
    lost: Vec<String>,
    /// The text of Script cards, read off the UI thread.
    scripts: HashMap<String, Result<Vec<Step>, String>>,
    reading: HashSet<String>,
    /// What each proposal card shows, with the card's `meta` it was read from.
    previews: HashMap<String, (serde_json::Value, Preview)>,
    /// The preview of each card whose end was on screen.
    seen: HashMap<String, u64>,
    scrolls: HashMap<String, ScrollHandle>,
    /// The new name of each proposal whose name is taken; never saved.
    names: HashMap<String, (Entity<InputState>, Subscription)>,
    /// Proposal cards with a save or an undo running.
    saving: HashSet<String>,
    /// The Tickets whose usage line is grown into its counts.
    usage_open: HashSet<String>,
    /// Pull request cards with a button's call to GitHub running.
    answering: HashSet<String>,
    paging: HashSet<String>,
    /// When each pull request card's checks were last asked, and why that failed.
    checked: HashMap<String, (Instant, Option<String>)>,
    /// A redraw is due for the next check.
    recheck: bool,
    look: Look,
    drawn_width: f32,
    viewer_focus: FocusHandle,
    dragging: bool,
    fitted: Rc<Cell<Bounds<Pixels>>>,
    _sub: Subscription,
}

impl CardsPanel {
    pub fn new(area: Entity<TerminalArea>, window: WindowId, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&area, |this, _, cx| {
            let open = this.is_open(cx);
            if open && !this.was_open {
                this.focus_first = true;
            }
            this.was_open = open;
            if !open {
                this.state.answered.clear();
                this.state.armed = None;
                this.look = Look::default();
            }
            cx.notify();
        });
        let live = cx.new(|cx| LivePanel::new(area.clone(), window, cx));
        let retro = cx.new(|_| RetroPanel::new(area.clone()));
        Self {
            retro,
            area,
            window,
            live,
            pressed_at: None,
            view: PanelTarget::Cards(CardFilter::All),
            origin: None,
            state: PanelState::default(),
            shown: Vec::new(),
            card_focus: HashMap::new(),
            focus: cx.focus_handle(),
            prior: None,
            focus_first: false,
            asked: None,
            was_open: false,
            pulses: Pulses::default(),
            notes: HashMap::new(),
            lost: Vec::new(),
            scripts: HashMap::new(),
            reading: HashSet::new(),
            previews: HashMap::new(),
            seen: HashMap::new(),
            scrolls: HashMap::new(),
            names: HashMap::new(),
            saving: HashSet::new(),
            usage_open: HashSet::new(),
            answering: HashSet::new(),
            paging: HashSet::new(),
            checked: HashMap::new(),
            recheck: false,
            look: Look::default(),
            drawn_width: PANEL_WIDTH,
            viewer_focus: cx.focus_handle(),
            dragging: false,
            fitted: Rc::default(),
            _sub: sub,
        }
    }

    pub fn is_open(&self, cx: &App) -> bool {
        let a = self.area.read(cx);
        a.cards_open() && a.cards_window() == self.window
    }

    /// The chip the panel hangs from.
    pub fn origin(&self) -> Option<&'static str> {
        self.origin
    }

    /// Open and showing this view.
    pub fn showing(&self, target: PanelTarget, cx: &App) -> bool {
        self.is_open(cx) && self.view.same_view(target)
    }

    /// Opens the panel on `target`, growing out of the chip `origin`.
    pub fn show(
        &mut self,
        target: PanelTarget,
        origin: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        self.origin = origin;
        self.switch(target, cx);
        let window = self.window;
        self.area.update(cx, |a, acx| a.open_cards_in(window, acx));
    }

    /// At `if target == PanelTarget::Retro && …`: The facts are read each time the view comes up,
    /// not while it stays.
    fn switch(&mut self, target: PanelTarget, cx: &mut Context<Self>) {
        if target == PanelTarget::Retro && !self.showing(target, cx) {
            self.retro.update(cx, RetroPanel::refresh);
        }
        if let PanelTarget::Cards(filter) = target {
            self.state.filter = filter;
            self.shown.clear();
        }
        self.view = target;
        self.look = Look::default();
        let on = target == PanelTarget::Sessions;
        self.live.update(cx, |l, lcx| l.set_active(on, lcx));
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn look(&self) -> &Look {
        &self.look
    }

    pub fn width(&self, window: f32) -> f32 {
        if self.look.wide.is_some() {
            panel_width(window)
        } else {
            PANEL_WIDTH
        }
    }

    pub fn settle_width(&mut self, window: &mut Window, cx: &mut Context<Self>) -> f32 {
        self.drop_hidden_look(cx);
        let target = self.width(window.viewport_size().width.as_f32());
        self.drawn_width = settle("cards-width", target, window, cx);
        self.drawn_width
    }

    fn drop_hidden_look(&mut self, cx: &App) {
        if self.look.wide.is_none() && self.look.grown.is_none() && self.look.open.is_none() {
            return;
        }
        let a = self.area.read(cx);
        let ticket = a.detail_ticket().filter(|_| a.tickets_enabled());
        let shown = visible(a.cards(), &self.state, ticket);
        let listed = |id: &str| {
            shown
                .iter()
                .any(|c| c.id == id && (self.state.show_put_aside || !is_put_aside(c)))
        };
        let widens = |id: &str| {
            a.cards().iter().filter(|c| c.id == id).any(|c| {
                let view = card_view(c, false, OffsetDateTime::now_utc());
                view.result.is_some() || !view.rows.is_empty()
            })
        };
        self.look.wide.take_if(|id| !listed(id) || !widens(id));
        let wide = self.look.wide.as_deref();
        let drawn = |s: &mut Shot| wide.is_none_or(|w| w == s.card) && listed(&s.card);
        self.look.grown.take_if(|s| !drawn(s));
        self.look.open.take_if(|s| !drawn(s));
    }

    /// Where the panel grown from a Session bar button hangs.
    pub fn pressed_at(&self) -> Option<Point<Pixels>> {
        self.pressed_at
    }

    #[cfg(test)]
    pub fn view(&self) -> PanelTarget {
        self.view
    }

    /// Puts the keyboard on a card (tests).
    #[cfg(test)]
    pub fn focus_card(&self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.card_focus.get(id).expect("a drawn card").clone();
        window.focus(&focus, cx);
    }

    /// The Retro view (tests).
    #[cfg(test)]
    pub fn retro(&self) -> &Entity<RetroPanel> {
        &self.retro
    }

    /// The Sessions view (tests).
    #[cfg(test)]
    pub fn live(&self) -> &Entity<LivePanel> {
        &self.live
    }

    /// A button of `session`, pressed at `at`: opens its live card, or collapses it back.
    pub fn toggle_session(
        &mut self,
        session: String,
        origin: &'static str,
        at: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let same = self.showing(PanelTarget::Sessions, cx)
            && self.origin == Some(origin)
            && self.live.read(cx).opened(cx).as_ref() == Some(&session);
        if same {
            self.dismiss(window, cx);
            return;
        }
        self.pressed_at = at;
        self.live.update(cx, |l, lcx| l.open_session(session, lcx));
        self.show(PanelTarget::Sessions, Some(origin), cx);
    }

    /// The Sessions view on the card of `session`, with the keyboard on it.
    pub fn show_asked(&mut self, session: String, cx: &mut Context<Self>) {
        self.pressed_at = None;
        self.live.update(cx, |l, lcx| l.ask(session, lcx));
        self.show(PanelTarget::Sessions, None, cx);
    }

    /// The Cards view with the keyboard on the card `id`, open, put aside or answered.
    ///
    /// At `Some(c) if !c.is_open() =>`: Listed although it is resolved, like one answered here.
    pub fn show_card(&mut self, id: String, cx: &mut Context<Self>) {
        self.pressed_at = None;
        self.show(PanelTarget::Cards(CardFilter::All), None, cx);
        let card = self.area.read(cx).cards().iter().find(|c| c.id == id);
        match card {
            Some(c) if is_put_aside(c) => self.state.show_put_aside = true,
            Some(c) if !c.is_open() => {
                self.state.answered.insert(id.clone());
            }
            _ => {}
        }
        self.asked = Some(id);
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.area.update(cx, |a, acx| a.set_cards_open(false, acx));
    }

    pub fn close_from(
        &mut self,
        origin: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let open = self.is_open(cx) && self.origin == Some(origin);
        if open {
            self.dismiss(window, cx);
        }
        open
    }

    /// Closes on the user's own request: the keyboard goes back where it was.
    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(prior) = self.prior.take() {
            window.focus(&prior, cx);
        }
        self.close(cx);
    }

    /// The card views the panel draws in its Cards view, in order.
    pub fn views(&self, cx: &App) -> Vec<CardView> {
        let a = self.area.read(cx);
        let now = OffsetDateTime::now_utc();
        let listed = self.listed(cx);
        visible(a.cards(), &self.state, a.detail_ticket())
            .iter()
            .map(|c| self.view_of(c, now, &listed, cx))
            .collect()
    }

    /// The Sessions with a live card.
    fn listed(&self, cx: &App) -> HashSet<String> {
        let records = self.area.read(cx).session_card_records();
        records.into_iter().map(|r| r.id.clone()).collect()
    }

    /// Puts the card's text on the clipboard and pulses the card.
    fn copy_text(&mut self, id: &str, cx: &mut Context<Self>) {
        let listed = self.listed(cx);
        let now = OffsetDateTime::now_utc();
        let area = self.area.read(cx);
        let Some(card) = area.cards().iter().find(|c| c.id == id) else {
            return;
        };
        let mut view = self.view_of(card, now, &listed, cx);
        // What "Show full" would uncover is part of the card.
        if view.expandable {
            view.body = card_view(card, true, now).body;
        }
        let text = copy::card_text(&view);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.pulses.fire(format!("card-{id}"));
        cx.notify();
    }

    fn save_page(&mut self, id: String, cx: &mut Context<Self>) {
        let area = self.area.read(cx);
        let card = area.cards().iter().find(|c| c.id == id).cloned();
        let (Some(card), Some(ws)) = (card, area.workspace().cloned()) else {
            return;
        };
        if !self.paging.insert(id.clone()) {
            return;
        }
        let name = result_page::page_name(&card);
        let chosen = cx.prompt_for_new_path(ws.root(), Some(&name));
        cx.spawn(async move |this, cx| {
            let saved = match chosen.await {
                Ok(Ok(Some(path))) => cx
                    .background_executor()
                    .spawn(async move { result_page::save_page(&card, &ws, &path) })
                    .await
                    .map(|()| true)
                    .map_err(|e| e.to_string()),
                Ok(Err(e)) => Err(format!("{e:#}")),
                _ => Ok(false),
            };
            let _ = this.update(cx, |this, cx| {
                this.paging.remove(&id);
                match saved {
                    Ok(true) => this.pulses.fire(format!("card-{id}")),
                    Ok(false) => {}
                    Err(why) => this.area.update(cx, |a, acx| {
                        a.set_notice(format!("Could not save the page: {why}"), acx);
                    }),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn view_of(
        &self,
        c: &Card,
        now: OffsetDateTime,
        listed: &HashSet<String>,
        cx: &App,
    ) -> CardView {
        let a = self.area.read(cx);
        let mut v = card_view(c, self.state.expanded.contains(&c.id), now);
        v.delivery = a.delivery_view(&c.id);
        let open = c
            .session
            .as_ref()
            .and_then(|s| a.session_terminal(s.as_str()));
        v.show_session = shows_session(&v, listed);
        v.unfolded = self.state.unfolded.contains(&c.id);
        v.chosen = effective_choice(&v.rows, self.state.chosen.get(&c.id).map(String::as_str));
        v.noted = self
            .notes
            .get(&c.id)
            .is_some_and(|(input, _)| !input.read(cx).value().trim().is_empty());
        v.chatting = self.state.chatting.contains(&c.id);
        v.part_open = self.state.parts_open.get(&c.id).copied();
        v.wide = self.look.wide.as_ref() == Some(&c.id);
        let grown = self.look.grown.as_ref().filter(|s| s.card == c.id);
        v.grown = grown.map(|s| s.index);
        if let Some(pr) = &mut v.pr {
            pr.busy = self.answering.contains(&c.id);
            pr.armed = self.state.armed.as_ref().is_some_and(|(id, _)| *id == c.id);
            pr.trouble = self.checked.get(&c.id).and_then(|(_, why)| why.clone());
        }
        let v = with_script(with_session(v, c, open), c, self.scripts.get(&c.id));
        if v.proposal.is_none() {
            return v;
        }
        let preview = self.previews.get(&c.id).map(|(_, p)| p.clone());
        let read = ProposalView {
            sightings: sightings(c, |session| a.session_terminal(session).map(|(n, _)| n)),
            seen: preview
                .as_ref()
                .is_some_and(|p| self.seen.get(&c.id) == Some(&p.fingerprint)),
            busy: self.saving.contains(&c.id),
            preview,
            ..ProposalView::default()
        };
        with_proposal(v, c, read)
    }

    pub fn set_filter(&mut self, filter: CardFilter, cx: &mut Context<Self>) {
        self.switch(PanelTarget::Cards(filter), cx);
    }

    pub fn set_show_resolved(&mut self, on: bool, cx: &mut Context<Self>) {
        self.state.show_resolved = on;
        cx.notify();
    }

    pub fn set_ticket_only(&mut self, on: bool, cx: &mut Context<Self>) {
        self.state.ticket_only = on;
        cx.notify();
    }

    /// Runs what a card button or key asked for.
    ///
    /// At `let shown = matches!(self.scripts.remove(&id), …`: Read again next time, so a refused
    /// save shows what is there now.
    ///
    /// At `this.pulses.fire("counts");`: The card usually leaves the list, so the open count
    /// confirms it.
    pub fn handle(&mut self, cmd: CardCmd, cx: &mut Context<Self>) {
        match cmd {
            CardCmd::Option { id, key } if self.pr_of(&id, cx).is_some() => {
                self.answer_pr(id, &key, Seen::default(), cx);
            }
            CardCmd::Merge { id, seen } => self.press_merge(id, seen, true, cx),
            CardCmd::Confirm { id, seen } => self.press_merge(id, seen, false, cx),
            CardCmd::MergeShown { id, seen } => self.answer_pr(id, pr_card::MERGE, seen, cx),
            CardCmd::Released(key) => {
                self.state.held.remove(key);
            }
            CardCmd::Pressed { key, held } => {
                if held || !self.state.held.insert(key) {
                    cx.stop_propagation();
                }
                return;
            }
            CardCmd::Seen { id, fingerprint } => {
                self.seen.insert(id, fingerprint);
            }
            CardCmd::Scroll { id, by } => self.scroll_draft(&id, by),
            CardCmd::Save {
                id,
                key,
                fingerprint,
            } => self.save(id, key, fingerprint, cx),
            CardCmd::Undo(id) => self.undo(id, cx),
            CardCmd::CopyText(id) => self.copy_text(&id, cx),
            CardCmd::SavePage(id) => self.save_page(id, cx),
            CardCmd::OpenMock(path) => {
                if let Err(e) = crate::webview::open_mock(&path) {
                    self.area.update(cx, |a, acx| {
                        a.set_notice(format!("Could not open the mock-up: {e}"), acx);
                    });
                }
            }
            CardCmd::Chat(id) => self.chat(id, cx),
            CardCmd::Option { id, key } => {
                let proposed = self.area.read(cx).cards().iter().any(|c| {
                    c.id == id && proposals::is_proposed(c) && (is_save(&key) || !c.is_open())
                });
                if proposed || self.saving.contains(&id) {
                    return;
                }
                if key == script::SAVE {
                    let shown = matches!(self.scripts.remove(&id), Some(Ok(_)));
                    if !shown {
                        return;
                    }
                }
                let resolved = self
                    .area
                    .update(cx, |a, acx| a.resolve_card_option(&id, &key, acx));
                cx.spawn(async move |this, cx| {
                    if resolved.recv_async().await == Ok(true) {
                        let _ = this.update(cx, |this, cx| {
                            this.pulses.fire("counts");
                            cx.notify();
                        });
                    }
                })
                .detach();
            }
            CardCmd::Choose { id, key } => {
                self.state.chosen.insert(id, key);
            }
            CardCmd::Send(_) | CardCmd::SendText(_) | CardCmd::Other(_) | CardCmd::Decline(_) => {
                if let Some((id, key, text)) = self.answer_of(&cmd, cx) {
                    self.send(id, &key, text, cx);
                }
            }
            CardCmd::Later(id) => self.area.update(cx, |a, acx| {
                if let Some(c) = a.cards().iter().find(|c| c.id == id) {
                    let on = !c.put_aside;
                    a.put_card_aside(&id, on, acx);
                }
            }),
            CardCmd::SendNow(id) => self.area.update(cx, |a, acx| a.send_delivery_now(&id, acx)),
            CardCmd::CancelDelivery(id) => {
                self.area.update(cx, |a, acx| a.cancel_delivery(&id, acx));
            }
            CardCmd::ToggleExpand(id) => self.state.toggle_expanded(&id),
            CardCmd::ToggleEvidence(id) => self.state.toggle_evidence(&id),
            CardCmd::OpenFile { path, line } => {
                self.area.update(cx, |a, acx| {
                    let target = OpenPath {
                        path,
                        line,
                        column: None,
                    };
                    a.open_at(&target, acx);
                    a.set_cards_open(false, acx);
                });
            }
            CardCmd::OpenDiff(id) => {
                self.area.update(cx, |a, acx| {
                    a.show_card_diff(&id, acx);
                    a.set_cards_open(false, acx);
                });
            }
            CardCmd::Escape(id) => {
                if !self.look.back()
                    && self.state.armed.take().is_none()
                    && !self.state.collapse(&id)
                {
                    self.close(cx);
                }
            }
            CardCmd::Widen(id) => self.look.widen(&id),
            CardCmd::Press(shot) => self.look.press(shot),
            CardCmd::TogglePart { id, index } => {
                self.look.grown.take_if(|s| s.card == id);
                self.state.toggle_part(&id, index);
            }
            CardCmd::OpenTicket(ticket) => {
                self.area.update(cx, |a, acx| {
                    a.open_ticket(&ticket, acx);
                    a.set_cards_open(false, acx);
                });
            }
            CardCmd::ShowSession(session) => {
                self.live.update(cx, |l, lcx| l.open_session(session, lcx));
                self.switch(PanelTarget::Sessions, cx);
            }
            CardCmd::Focus(terminal) => {
                self.area.update(cx, |a, acx| {
                    a.activate(terminal, acx);
                    a.set_cards_open(false, acx);
                });
            }
            CardCmd::Open(id) => {
                self.area.update(cx, |a, acx| {
                    a.open_card(&id, acx);
                    a.set_cards_open(false, acx);
                });
            }
        }
        cx.notify();
    }

    /// The facts of the open pull request card `id`.
    fn pr_of(&self, id: &str, cx: &App) -> Option<PrFacts> {
        let card = self.area.read(cx).cards().iter().find(|c| c.id == id)?;
        PrFacts::of(card).filter(|_| card.is_open())
    }

    /// Merge or Discard: one call to GitHub at a time per card.
    fn answer_pr(&mut self, id: String, key: &str, seen: Seen, cx: &mut Context<Self>) {
        self.state.armed = None;
        let blocked = self
            .pr_of(&id, cx)
            .is_some_and(|f| f.merge_blocked().is_some());
        if (key == pr_card::MERGE && blocked) || !self.answering.insert(id.clone()) {
            return;
        }
        // The result stays listed, on the card.
        self.state.answered.insert(id.clone());
        let resolved = self
            .area
            .update(cx, |a, acx| a.answer_pr_card(&id, key, seen, acx));
        cx.spawn(async move |this, cx| {
            let done = resolved.recv_async().await == Ok(true);
            let _ = this.update(cx, |this, cx| {
                this.answering.remove(&id);
                if done {
                    this.pulses.fire(format!("card-{id}"));
                    this.pulses.fire("counts");
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// `M` (`arms`) or Enter on the card showing `seen`: merges when `M` was pressed before on
    /// that. A key not released since its last press is held, and its presses are not counted.
    fn press_merge(&mut self, id: String, seen: Seen, arms: bool, cx: &mut Context<Self>) {
        if !self.state.held.insert(if arms { "m" } else { "enter" }) {
            return;
        }
        let Some(facts) = self.pr_of(&id, cx) else {
            return;
        };
        if facts.merge_blocked().is_some() || self.answering.contains(&id) {
            return;
        }
        let pressed = (id.clone(), seen.clone());
        if self.state.armed.as_ref() == Some(&pressed) {
            self.answer_pr(id, pr_card::MERGE, seen, cx);
        } else if arms {
            self.state.armed = Some(pressed);
        }
    }

    /// Shows the card's Session and, when that worked, marks the card "In conversation".
    fn chat(&mut self, id: String, cx: &mut Context<Self>) {
        self.state.armed = None;
        let window = self.window;
        let session = self.area.read(cx).cards().iter().find(|c| c.id == id);
        let session = session.and_then(|c| c.session.as_ref());
        let session = session.map(|s| s.as_str().to_owned());
        let shown = self
            .area
            .update(cx, |a, acx| a.chat_session(window, session.as_deref(), acx));
        cx.spawn(async move |this, cx| {
            if shown.recv_async().await == Ok(true) {
                let _ = this.update(cx, |this, cx| {
                    this.state.chatting.insert(id);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Asks GitHub about the pull request cards on screen that are due, and arranges the redraw
    /// that asks again. A panel that is not drawn asks nothing.
    fn watch_checks(&mut self, drawn: &[String], cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let mut next: Option<Duration> = None;
        for id in drawn {
            let since = self.checked.get(id).map(|(at, _)| now - *at);
            let wait = match since {
                Some(since) if since < CHECKS_EVERY => CHECKS_EVERY - since,
                _ if self.answering.contains(id) => CHECKS_EVERY,
                _ => {
                    self.check(id.clone(), now, cx);
                    CHECKS_EVERY
                }
            };
            next = Some(next.map_or(wait, |n| n.min(wait)));
        }
        if let Some(wait) = next
            && !self.recheck
        {
            self.recheck = true;
            let timer = cx.background_executor().timer(wait);
            cx.spawn(async move |this, cx| {
                timer.await;
                let _ = this.update(cx, |this, cx| {
                    this.recheck = false;
                    cx.notify();
                });
            })
            .detach();
        }
    }

    fn check(&mut self, id: String, now: Instant, cx: &mut Context<Self>) {
        let why = self.checked.get(&id).and_then(|(_, why)| why.clone());
        self.checked.insert(id.clone(), (now, why));
        let asked = self.area.update(cx, |a, acx| a.refresh_pr_card(&id, acx));
        cx.spawn(async move |this, cx| {
            let Ok(result) = asked.recv_async().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let why = match result {
                    Ok(resolved) => {
                        if resolved {
                            this.state.answered.insert(id.clone());
                        }
                        None
                    }
                    Err(e) => Some(format!("Could not ask GitHub: {e}")),
                };
                if let Some(checked) = this.checked.get_mut(&id) {
                    checked.1 = why;
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A card an agent raised again takes the place of the old one: the keyboard, the typed
    /// text and the "In conversation" mark go with it.
    fn follow_replaced(&mut self, cards: &[Card], window: &mut Window, cx: &mut Context<Self>) {
        for old in cards.iter().filter(|c| !c.is_open()) {
            let Some(new) = successor(old, cards) else {
                continue;
            };
            if !self.card_focus.contains_key(&new.id)
                && let Some(focus) = self.card_focus.remove(&old.id)
            {
                self.card_focus.insert(new.id.clone(), focus);
            }
            if !self.notes.contains_key(&new.id)
                && let Some((input, _)) = self.notes.remove(&old.id)
            {
                let sub = Self::listen(&input, new.id.clone(), window, cx);
                self.notes.insert(new.id.clone(), (input, sub));
            }
            if self.state.chatting.remove(&old.id) {
                self.state.chatting.insert(new.id.clone());
            }
            for id in self.shown.iter_mut().filter(|id| **id == old.id) {
                id.clone_from(&new.id);
            }
        }
    }

    /// Ctrl+Enter in the text box of card `id` sends it; typing redraws.
    fn listen(
        input: &Entity<InputState>,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(
            input,
            window,
            move |this, _, event, window, cx| match event {
                InputEvent::PressEnter {
                    secondary: true, ..
                } => this.on_card(CardCmd::SendText(id.clone()), window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        )
    }

    /// What `cmd` would send: the card, the option key and the text. `None` when nothing.
    fn answer_of(&self, cmd: &CardCmd, cx: &App) -> Option<(String, String, Option<String>)> {
        let id = match cmd {
            CardCmd::Send(id)
            | CardCmd::SendText(id)
            | CardCmd::Other(id)
            | CardCmd::Decline(id) => id,
            _ => return None,
        };
        let card = self.area.read(cx).cards().iter().find(|c| c.id == *id)?;
        if !card.is_open() || script::is_script(card) {
            return None;
        }
        let agent = card.meta["type"] == DECISION_META;
        let text = self
            .notes
            .get(id)
            .map(|(input, _)| input.read(cx).value().to_string())
            .unwrap_or_default();
        let rows: Vec<OptionRow> = card.options.iter().map(OptionRow::from).collect();
        let stored = self.state.chosen.get(id).map(String::as_str);
        let chosen = effective_choice(&rows, stored);
        let how = match cmd {
            CardCmd::SendText(_) => How::FromBox,
            CardCmd::Other(_) => How::Other,
            CardCmd::Decline(_) => How::Decline,
            _ => How::Send,
        };
        let (key, text) = answer_for(agent, how, chosen.as_deref(), &text)?;
        Some((id.clone(), key, text))
    }

    /// Answers a Decision card; what was typed and chosen is kept if that fails.
    fn send(&mut self, id: String, key: &str, text: Option<String>, cx: &mut Context<Self>) {
        self.state.answered.insert(id.clone());
        let resolved = self
            .area
            .update(cx, |a, acx| a.answer_card_option(&id, key, text, acx));
        cx.spawn(async move |this, cx| {
            let sent = resolved.recv_async().await == Ok(true);
            let _ = this.update(cx, |this, cx| {
                if sent {
                    this.notes.remove(&id);
                    this.state.chosen.remove(&id);
                    this.pulses.fire(format!("card-{id}"));
                    this.pulses.fire("counts");
                } else {
                    this.state.answered.remove(&id);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Drops the text boxes of cards that closed without this panel, keeping what was typed.
    fn drop_stale_notes(&mut self, cards: &[Card], cx: &App) {
        for card in cards.iter().filter(|c| !c.is_open()) {
            if self.state.answered.contains(&card.id) {
                continue;
            }
            let Some((input, _)) = self.notes.remove(&card.id) else {
                continue;
            };
            let text = input.read(cx).value().trim().to_owned();
            if text.is_empty() {
                continue;
            }
            let how = match &card.resolved {
                Some(r) if r.option_key == REPLACED => "replaced",
                _ => "answered",
            };
            self.lost.push(format!(
                "\"{}\" was {how} before your text was sent: {text}",
                card.title
            ));
        }
    }

    /// The text box of an agent's open card, made when the card is first drawn.
    fn note_for(
        &mut self,
        card: &Card,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<InputState>> {
        if !card.is_open() || card.meta["type"] != DECISION_META {
            return None;
        }
        if let Some((input, _)) = self.notes.get(&card.id) {
            return Some(input.clone());
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Anything to add?"));
        let sub = Self::listen(&input, card.id.clone(), window, cx);
        self.notes.insert(card.id.clone(), (input.clone(), sub));
        Some(input)
    }

    /// Starts reading the text of an open Script card that is not here yet.
    fn read_script(&mut self, card: &Card, cx: &mut Context<Self>) {
        if !card.is_open()
            || !script::is_script(card)
            || proposals::is_proposed(card)
            || self.scripts.contains_key(&card.id)
            || !self.reading.insert(card.id.clone())
        {
            return;
        }
        let dirs = self.area.read(cx).dirs().clone();
        let card = card.clone();
        cx.spawn(async move |this, cx| {
            let id = card.id.clone();
            let read = cx
                .background_executor()
                .spawn(async move { script::steps_of(&dirs, &card).map_err(|e| e.to_string()) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.reading.remove(&id);
                this.scripts.insert(id, read);
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether card `id` stays listed although it is resolved.
    #[cfg(test)]
    pub(crate) fn kept(&self, id: &str) -> bool {
        self.state.answered.contains(id)
    }

    /// The fingerprint of what proposal `id` shows, and whether its end was on screen.
    #[cfg(test)]
    pub(crate) fn draft_state(&self, id: &str) -> Option<(u64, bool)> {
        let (_, preview) = self.previews.get(id)?;
        let seen = self.seen.get(id) == Some(&preview.fingerprint);
        Some((preview.fingerprint, seen))
    }

    /// The name typed for a proposal whose name is taken.
    fn typed_name(&self, id: &str, cx: &App) -> Option<String> {
        let (input, _) = self.names.get(id)?;
        let typed = input.read(cx).value().trim().to_owned();
        (!typed.is_empty()).then_some(typed)
    }

    /// Starts reading what an open proposal card would save, when that is not here or is old.
    fn read_proposal(&mut self, card: &Card, window: &mut Window, cx: &mut Context<Self>) {
        if !card.is_open() || !proposals::is_proposed(card) {
            return;
        }
        let id = card.id.clone();
        self.scrolls.entry(id.clone()).or_default();
        let preview = self.previews.get(&id);
        if preview.is_some_and(|(_, p)| p.rename) && !self.names.contains_key(&id) {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("new-name"));
            let sub = cx.subscribe(&input, |_, _, _: &InputEvent, cx| cx.notify());
            self.names.insert(id.clone(), (input, sub));
        }
        let name = self.typed_name(&id, cx);
        let current = self
            .previews
            .get(&id)
            .is_some_and(|(meta, p)| *meta == card.meta && p.name == name);
        if current || !self.reading.insert(id.clone()) {
            return;
        }
        let dirs = self.area.read(cx).dirs().clone();
        let user_dir = match cx.try_global::<UserConfig>() {
            Some(set) => Some(set.0.clone()),
            None => proposals::user_config(&dirs, |k| std::env::var_os(k)),
        };
        let card = card.clone();
        cx.spawn(async move |this, cx| {
            let meta = card.meta.clone();
            let read = cx
                .background_executor()
                .spawn(async move {
                    let name = name.as_deref();
                    proposal::read_preview(&dirs, &card, name, user_dir.as_deref())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.reading.remove(&id);
                if let Some(scroll) = this.scrolls.get(&id)
                    && this
                        .previews
                        .get(&id)
                        .is_none_or(|(_, p)| p.fingerprint != read.fingerprint)
                {
                    scroll.set_offset(Point::default());
                }
                this.previews.insert(id, (meta, read));
                cx.notify();
            });
        })
        .detach();
    }

    fn scroll_draft(&mut self, id: &str, by: i32) {
        let Some(scroll) = self.scrolls.get(id) else {
            return;
        };
        let mut offset = scroll.offset();
        #[allow(clippy::cast_precision_loss)]
        let moved = offset.y - px(by as f32);
        offset.y = moved.max(-scroll.max_offset().y).min(px(0.0));
        scroll.set_offset(offset);
    }

    /// Saves once, and only what the card showed to its end.
    fn save(&mut self, id: String, key: String, fingerprint: u64, cx: &mut Context<Self>) {
        let typed = self.typed_name(&id, cx);
        let Some((_, preview)) = self.previews.get(&id) else {
            return;
        };
        if preview.fingerprint != fingerprint
            || self.seen.get(&id) != Some(&fingerprint)
            || !preview.save.contains(&key)
            || preview.name != typed
            || !self.saving.insert(id.clone())
        {
            return;
        }
        let name = preview.name.clone();
        self.state.answered.insert(id.clone());
        let saved = self
            .area
            .update(cx, |a, acx| a.answer_card_option(&id, &key, name, acx));
        cx.spawn(async move |this, cx| {
            let saved = saved.recv_async().await == Ok(true);
            let _ = this.update(cx, |this, cx| {
                this.saving.remove(&id);
                this.previews.remove(&id);
                if saved {
                    this.pulses.fire("counts");
                } else {
                    this.state.answered.remove(&id);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn undo(&mut self, id: String, cx: &mut Context<Self>) {
        if !self.saving.insert(id.clone()) {
            return;
        }
        let dirs = self.area.read(cx).dirs().clone();
        cx.spawn(async move |this, cx| {
            let card = id.clone();
            let undone = cx
                .background_executor()
                .spawn(async move { proposals::undo(&CardStore::new(dirs.cards_file()), &card) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.saving.remove(&id);
                let said = match undone {
                    Ok(files) => format!("Took back {} file(s).", files.len()),
                    Err(e) => format!("Could not take it back: {e}"),
                };
                this.area.update(cx, |a, acx| a.set_notice(said, acx));
                cx.notify();
            });
        })
        .detach();
    }

    /// At `let focus = match &cmd`: What answers a card leaves the keyboard on it; a card put away
    /// takes it with it.
    pub(crate) fn on_card(&mut self, cmd: CardCmd, window: &mut Window, cx: &mut Context<Self>) {
        let escape = matches!(cmd, CardCmd::Escape(_));
        let focus = match &cmd {
            CardCmd::Later(_) | CardCmd::ShowSession(_) => Some(self.focus.clone()),
            CardCmd::Widen(id) => self.card_focus.get(id).cloned(),
            _ => self
                .answer_of(&cmd, cx)
                .and_then(|(id, ..)| self.card_focus.get(&id).cloned()),
        };
        self.handle(cmd, cx);
        if let Some(focus) = focus {
            window.focus(&focus, cx);
        }
        if escape
            && !self.is_open(cx)
            && let Some(prior) = self.prior.take()
        {
            window.focus(&prior, cx);
        }
    }

    /// One tab per view with something in it, and always the one shown.
    fn render_tabs(&self, sessions: bool, cx: &mut Context<Self>) -> AnyElement {
        let (needs, cards, tickets) = {
            let a = self.area.read(cx);
            (
                !a.needs_you().is_empty(),
                !a.cards().is_empty(),
                !a.tickets_awaiting().is_empty(),
            )
        };
        let retro = {
            let a = self.area.read(cx);
            a.settings().is_some_and(|s| s.retro.on)
                || a.workspace()
                    .is_some_and(|ws| ws.root().join(".kiln").join("retro").is_dir())
        };
        let tabs = [
            ("Sessions", PanelTarget::Sessions, sessions),
            ("Retro", PanelTarget::Retro, retro),
            ("Needs you", PanelTarget::NeedsYou, needs),
            ("Cards", PanelTarget::Cards(CardFilter::All), cards),
            ("Tickets", PanelTarget::Tickets, tickets),
        ];
        let mut row = div().flex().flex_wrap().items_center().gap(space::XS);
        for (label, target, has) in tabs {
            let on = self.view.same_view(target);
            if !has && !on {
                continue;
            }
            row = row.child(
                Button::new(SharedString::from(format!("panel-tab-{label}")))
                    .small()
                    .h(HIT_TARGET)
                    .ghost()
                    .label(label)
                    .selected(on)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if !this.view.same_view(target) {
                            this.switch(target, cx);
                        }
                    })),
            );
        }
        if self.area.read(cx).saving_cards() {
            row = row.child(busy_after(
                div()
                    .text_size(text::SMALL)
                    .text_color(cx.theme().muted_foreground)
                    .child("Saving\u{2026}"),
                "cards-saving",
            ));
        }
        row = row.child(div().flex_1()).child(
            Button::new("panel-close")
                .small()
                .h(HIT_TARGET)
                .ghost()
                .icon(IconName::Close)
                .tooltip("Close")
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.dismiss(window, cx))),
        );
        row.into_any_element()
    }

    /// A compact row card for a waiting Session or Ticket.
    fn render_row(
        &self,
        id: SharedString,
        title: String,
        detail: String,
        terminal: Option<TerminalId>,
        ticket: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let number = terminal.and_then(|t| {
            let list = self.area.read(cx).numbers().list();
            list.into_iter().find(|(_, x)| *x == t).map(|(n, _)| n)
        });
        let mut buttons = div().flex().flex_wrap().items_center().gap(space::XS);
        if let (Some(number), Some(terminal)) = (number, terminal) {
            buttons = buttons.child(
                Button::new(SharedString::from(format!("{id}-session")))
                    .small()
                    .h(HIT_TARGET)
                    .primary()
                    .label(format!("Session {number}"))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.handle(CardCmd::Focus(terminal), cx);
                    })),
            );
        }
        if let Some(ticket) = ticket {
            buttons = buttons.child(
                Button::new(SharedString::from(format!("{id}-ticket")))
                    .small()
                    .h(HIT_TARGET)
                    .ghost()
                    .label("Open Ticket")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.area.update(cx, |a, acx| {
                            a.open_ticket(&ticket, acx);
                            a.set_cards_open(false, acx);
                        });
                    })),
            );
        }
        div()
            .id(id)
            .flex()
            .flex_none()
            .flex_col()
            .gap(space::SM)
            .p(space::LG)
            .rounded(radius::LG)
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .child(
                div()
                    .text_size(text::TITLE)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                div()
                    .text_size(text::SMALL)
                    .text_color(theme.muted_foreground)
                    .child(detail),
            )
            .child(buttons)
            .into_any_element()
    }

    fn render_needs(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let rows = self.area.read(cx).needs_you();
        rows.into_iter()
            .map(|r| {
                let id = SharedString::from(format!("needs-row-{}", r.session));
                self.render_row(id, r.label, r.message, Some(r.terminal), None, cx)
            })
            .collect()
    }

    fn render_tickets(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let rows = self.area.read(cx).tickets_awaiting();
        rows.into_iter()
            .map(|r| {
                let id = SharedString::from(format!("ticket-row-{}", r.id));
                let title = format!("{}  {}", r.id, r.title).trim_end().to_owned();
                let open = r.local.then(|| r.id.clone());
                self.render_row(id, title, r.why, r.terminal, open, cx)
            })
            .collect()
    }

    /// The Cards view: filters, the "show resolved" and "this ticket only" switches, the cards.
    ///
    /// At `let reading = !self.focus_first`: The card being read never moves: new ones wait at the
    /// end.
    ///
    /// At `let (aside, mut drawn): (Vec<&Card>, Vec<&Card>)`: Put-aside cards wait under their
    /// fold, after the open ones.
    ///
    /// At `let usage = open_ticket`: Under the header of a Ticket's cards: what its Sessions used.
    ///
    /// At `for (rank, c) in (0_u32..).zip(&drawn)`: Decisions come first in `shown`, so the leading
    /// card is also staged first.
    fn render_cards(
        &mut self,
        listed: &HashSet<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let (cards, open_ticket) = {
            let a = self.area.read(cx);
            let ticket = a.detail_ticket().filter(|_| a.tickets_enabled());
            (a.cards().to_vec(), ticket.map(str::to_owned))
        };
        let now = OffsetDateTime::now_utc();
        self.follow_replaced(&cards, window, cx);
        self.drop_stale_notes(&cards, cx);
        let mut shown = visible(&cards, &self.state, open_ticket.as_deref());
        let reading = !self.focus_first
            && self
                .card_focus
                .values()
                .any(|f| f.contains_focused(window, cx));
        if reading {
            shown = hold_order(shown, &self.shown);
        }
        let asked = self.asked.take();
        if let Some(i) = shown.iter().position(|c| Some(&c.id) == asked.as_ref()) {
            shown[..=i].rotate_right(1);
        }
        self.shown = shown.iter().map(|c| c.id.clone()).collect();
        let (aside, mut drawn): (Vec<&Card>, Vec<&Card>) =
            shown.iter().copied().partition(|c| is_put_aside(c));
        let after_open = drawn.iter().rposition(|c| c.is_open()).map_or(0, |i| i + 1);
        let mut fold_at = (!aside.is_empty()).then_some(after_open);
        let aside_count = aside.len();
        if self.state.show_put_aside {
            drawn.splice(after_open..after_open, aside);
        }
        let mut list_height = LIST_HEIGHT;
        if let Some(wide) = &self.look.wide {
            drawn.retain(|c| c.id == *wide);
            fold_at = None;
            list_height = LIST_HEIGHT.max(window.viewport_size().height.as_f32() - 160.0);
        }
        for c in &shown {
            self.card_focus
                .entry(c.id.clone())
                .or_insert_with(|| cx.focus_handle().tab_stop(true));
        }
        if let Some(id) = &asked
            && let Some(focus) = self.card_focus.get(id)
        {
            self.focus_first = false;
            self.prior = window.focused(cx);
            window.focus(focus, cx);
        }
        if self.focus_first
            && let Some(first) = drawn.first().and_then(|c| self.card_focus.get(&c.id))
        {
            self.focus_first = false;
            self.prior = window.focused(cx);
            window.focus(first, cx);
        }
        // The second press counts only on the card it was asked on, showing the same commit.
        if let Some((id, seen)) = &self.state.armed {
            let focused = self
                .card_focus
                .get(id)
                .is_some_and(|f| f.is_focused(window));
            let same = self.pr_of(id, cx).is_some_and(|f| f.seen() == *seen);
            if !focused || !same {
                self.state.armed = None;
            }
        }
        let watched: Vec<String> = drawn
            .iter()
            .filter(|c| c.is_open() && pr_card::is_pr(c))
            .map(|c| c.id.clone())
            .collect();
        self.watch_checks(&watched, cx);
        let (decisions, infos) = open_counts(&cards);

        let mut header = div().flex().flex_wrap().items_center().gap(space::SM);
        if !cards.is_empty() {
            let mut filters = div().flex().items_center().gap(space::XS);
            for f in CardFilter::ALL {
                filters = filters.child(
                    Button::new(SharedString::from(format!("cards-filter-{}", f.label())))
                        .small()
                        .h(HIT_TARGET)
                        .ghost()
                        .label(f.label())
                        .selected(self.state.filter == f)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.set_filter(f, cx);
                        })),
                );
            }
            header = header.child(filters);
        }
        if cards.iter().any(|c| !c.is_open()) {
            header = header.child(
                Checkbox::new("cards-show-resolved")
                    .min_h(HIT_TARGET)
                    .py(space::XS)
                    .label("Show resolved")
                    .checked(self.state.show_resolved)
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        this.set_show_resolved(*on, cx);
                    })),
            );
        }
        if let Some(t) = &open_ticket
            && !cards.is_empty()
        {
            header = header.child(
                Checkbox::new("cards-ticket-only")
                    .min_h(HIT_TARGET)
                    .py(space::XS)
                    .label(format!("Only {t}"))
                    .checked(self.state.ticket_only)
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        this.set_ticket_only(*on, cx);
                    })),
            );
        }

        let usage = open_ticket
            .as_ref()
            .filter(|_| self.state.ticket_only)
            .and_then(|t| {
                let subject = Subject::Ticket(t.clone());
                let total = self.area.read(cx).usage_totals().get(&subject)?.clone();
                let key = t.clone();
                let grown = self.usage_open.contains(t);
                let toggle = cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if !this.usage_open.remove(&key) {
                        this.usage_open.insert(key.clone());
                    }
                    cx.notify();
                });
                Some(usage_line(
                    "cards-usage",
                    &subject,
                    &total,
                    Some(t),
                    grown,
                    toggle,
                    window,
                    cx,
                ))
            });

        let mut list = Vec::new();
        for (n, message) in self.lost.iter().enumerate() {
            list.push(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(space::SM)
                    .text_size(text::SMALL)
                    .text_color(theme.warning)
                    .child(div().flex_1().min_w_0().child(message.clone()))
                    .child(
                        Button::new(("cards-lost", n))
                            .xsmall()
                            .h(HIT_TARGET)
                            .ghost()
                            .label("Dismiss")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if n < this.lost.len() {
                                    this.lost.remove(n);
                                }
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
        }
        if shown.is_empty() {
            list.push(
                div()
                    .text_size(text::BODY)
                    .text_color(theme.muted_foreground)
                    .child(if cards.is_empty() {
                        "No cards yet."
                    } else {
                        "No cards match."
                    })
                    .into_any_element(),
            );
        }
        for (rank, c) in (0_u32..).zip(&drawn) {
            self.read_script(c, cx);
            self.read_proposal(c, window, cx);
            let note = self.note_for(c, window, cx);
            let view = self.view_of(c, now, listed, cx);
            let focus = self
                .card_focus
                .get(&c.id)
                .cloned()
                .unwrap_or_else(|| cx.focus_handle());
            let ui = CardUi {
                note: note.as_ref(),
                scroll: self.scrolls.get(&c.id),
                name: self.names.get(&c.id).map(|(input, _)| input),
                pulse: self.pulses.count(&format!("card-{}", c.id)),
            };
            let card = render_card(&view, ui, &focus, window, &theme, cx, Self::on_card);
            list.push(
                staged(
                    div().flex_none().child(card),
                    SharedString::from(format!("card-stage-{}", c.id)),
                    rank.min(4),
                )
                .into_any_element(),
            );
        }
        if let Some(at) = fold_at {
            let open = self.state.show_put_aside;
            let mark = if open { "\u{25be}" } else { "\u{25b8}" };
            let toggle = Button::new("cards-put-aside")
                .small()
                .h(HIT_TARGET)
                .ghost()
                .label(format!("{mark} Put aside ({aside_count})"))
                .selected(open)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.state.show_put_aside = !this.state.show_put_aside;
                    cx.notify();
                }));
            list.insert(
                self.lost.len() + at,
                div().flex().flex_none().child(toggle).into_any_element(),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap(space::SM)
            .child(
                div()
                    .relative()
                    .text_size(text::SMALL)
                    .text_color(theme.muted_foreground)
                    .child(format!(
                        "{decisions} decision{} and {infos} info open",
                        if decisions == 1 { "" } else { "s" }
                    ))
                    .children(pulse(
                        "cards-count-pulse",
                        self.pulses.count("counts"),
                        theme.success,
                    )),
            )
            .child(header)
            .children(usage)
            .child(scrolling_within(list_height, list))
            .into_any_element()
    }
}

/// A list that scrolls (and bounces) once it is taller than the panel allows.
pub(crate) fn scrolling(children: Vec<AnyElement>) -> impl IntoElement {
    scrolling_within(LIST_HEIGHT, children)
}

fn scrolling_within(height: f32, children: Vec<AnyElement>) -> impl IntoElement {
    div()
        .id("cards-scroll")
        .flex()
        .flex_col()
        .gap(space::SM)
        .max_h(px(height))
        .children(children)
        .overflow_y_scrollbar()
        .scroll_bounce(true)
}

impl Render for CardsPanel {
    /// At `if std::mem::take(&mut self.focus_first)`: No card took the keyboard: the panel does, so
    /// that Esc closes it.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let listed = self.listed(cx);
        let tabs = self.render_tabs(!listed.is_empty(), cx);
        let body = match self.view {
            PanelTarget::Cards(_) => self.render_cards(&listed, window, cx),
            PanelTarget::NeedsYou => {
                let mut rows = self.render_needs(cx);
                if rows.is_empty() {
                    rows.push(quiet("Nothing needs you.", &theme));
                }
                scrolling(rows).into_any_element()
            }
            PanelTarget::Tickets => {
                let mut rows = self.render_tickets(cx);
                if rows.is_empty() {
                    rows.push(quiet("No Tickets await you.", &theme));
                }
                scrolling(rows).into_any_element()
            }
            PanelTarget::Retro => self.retro.clone().into_any_element(),
            PanelTarget::Sessions => self.live.clone().into_any_element(),
        };
        if std::mem::take(&mut self.focus_first) {
            self.prior = window.focused(cx);
            window.focus(&self.focus, cx);
        }

        div()
            .id("cards-panel")
            .key_context("KilnPanel")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &ClosePanel, window, cx| {
                if this.look.back() {
                    cx.notify();
                } else {
                    this.dismiss(window, cx);
                }
            }))
            .occlude()
            .flex()
            .flex_col()
            .gap(space::SM)
            .p(space::SM)
            .w(px(self.drawn_width))
            .rounded(radius::LG)
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .shadow_lg()
            .child(tabs)
            .child(body)
            .child(crate::ui::paint_probe("cards-panel"))
    }
}

pub(crate) fn quiet(message: &'static str, theme: &Theme) -> AnyElement {
    div()
        .text_size(text::BODY)
        .text_color(theme.muted_foreground)
        .child(message)
        .into_any_element()
}
