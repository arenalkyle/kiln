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

use gpui::{
    Action, AnyElement, App, Bounds, Context, Entity, FocusHandle, IntoElement, KeyBinding, Pixels,
    Render, ScrollHandle, Subscription, Window, actions, div, prelude::*, px,
};
use gpui_component::input::InputState;
use gpui_component::{ActiveTheme, Theme};
use kiln_core::pr_card::{self, Seen};
use kiln_core::scripts::card::Step;
use kiln_core::windows::WindowId;

use crate::cards_model::{CardFilter, PanelState, PanelTarget, Preview};
use crate::live_card::LivePanel;
use crate::retro_view::RetroPanel;
use crate::terminal_area::TerminalArea;
use crate::tokens::{radius, space, text};
use crate::ui::Pulses;
use crate::wide_view::Look;

mod answer;
mod answering;
mod card;
mod card_views;
mod commands;
mod copy;
mod drafts;
mod evidence;
mod export;
mod inbox;
mod list;
mod panel_view;
mod pr;
mod pr_actions;
mod proposal;
mod result;
mod tabs;
mod viewer;

pub(crate) use card::markdown;
pub use card::{CardUi, render_card};
pub use commands::CardCmd;
pub(crate) use list::scrolling;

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

/// Handler type of [`render_card`]: one entry point for everything a card can ask for.
pub type CardHandler<V> = fn(&mut V, CardCmd, &mut Window, &mut Context<V>);

/// The panel: a tab per view that has something, then the view.
pub struct CardsPanel {
    area: Entity<TerminalArea>,
    window: WindowId,
    retro: Entity<RetroPanel>,
    live: Entity<LivePanel>,
    view: PanelTarget,
    panel_view: panel_view::State,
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
    pulses: Pulses,
    /// The text box of each open agent card, kept while the panel is closed; never saved.
    notes: HashMap<String, (Entity<InputState>, Subscription)>,
    /// Typed text whose card was answered or replaced elsewhere, until dismissed.
    lost: Vec<String>,
    /// The text of Script cards, read off the UI thread.
    scripts: HashMap<String, Result<Vec<Step>, String>>,
    drafts: drafts::State,
    hiding: Option<inbox::Hiding>,
    /// What each proposal card shows, with the card's `meta` it was read from.
    previews: HashMap<String, (serde_json::Value, Preview)>,
    /// The preview of each card whose end was on screen.
    seen: HashMap<String, u64>,
    scrolls: HashMap<String, ScrollHandle>,
    /// The new name of each proposal whose name is taken; never saved.
    names: HashMap<String, (Entity<InputState>, Subscription)>,
    /// Proposal cards with a save or an undo running.
    saving: HashSet<String>,
    list: list::State,
    /// Pull request cards with a button's call to GitHub running.
    answering: HashSet<String>,
    export: export::State,
    /// When each pull request card's checks were last asked, and why that failed.
    checked: HashMap<String, (Instant, Option<String>)>,
    pr_actions: pr_actions::State,
    look: Look,
    drawn_width: f32,
    viewer_focus: FocusHandle,
    dragging: bool,
    fitted: Rc<Cell<Bounds<Pixels>>>,
    _sub: Subscription,
}

impl CardsPanel {
    pub fn new(area: Entity<TerminalArea>, window: WindowId, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&area, |this, _, cx| this.area_changed(cx));
        let live = cx.new(|cx| LivePanel::new(area.clone(), window, cx));
        let retro = cx.new(|_| RetroPanel::new(area.clone()));
        Self {
            retro,
            area,
            window,
            live,
            panel_view: panel_view::State::default(),
            view: PanelTarget::Cards(CardFilter::All),
            state: PanelState::default(),
            shown: Vec::new(),
            card_focus: HashMap::new(),
            focus: cx.focus_handle(),
            prior: None,
            focus_first: false,
            asked: None,
            pulses: Pulses::default(),
            notes: HashMap::new(),
            lost: Vec::new(),
            scripts: HashMap::new(),
            drafts: drafts::State::default(),
            hiding: None,
            previews: HashMap::new(),
            seen: HashMap::new(),
            scrolls: HashMap::new(),
            names: HashMap::new(),
            saving: HashSet::new(),
            list: list::State::default(),
            answering: HashSet::new(),
            export: export::State::default(),
            checked: HashMap::new(),
            pr_actions: pr_actions::State::default(),
            look: Look::default(),
            drawn_width: PANEL_WIDTH,
            viewer_focus: cx.focus_handle(),
            dragging: false,
            fitted: Rc::default(),
            _sub: sub,
        }
    }

    /// Runs what a card button or key asked for.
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
                self.press_key(key, held, cx);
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
            CardCmd::OpenMock(path) => self.open_mock(&path, cx),
            CardCmd::Chat(id) => self.chat(id, cx),
            CardCmd::Option { id, key } => {
                if !self.choose_option(id, key, cx) {
                    return;
                }
            }
            CardCmd::Choose { id, key } => {
                self.state.chosen.insert(id, key);
            }
            CardCmd::Send(_) | CardCmd::SendText(_) | CardCmd::Other(_) | CardCmd::Decline(_) => {
                self.send_typed(&cmd, cx);
            }
            CardCmd::Later(id) => self.later(id, cx),
            CardCmd::SendNow(id) => self.area.update(cx, |a, acx| a.send_delivery_now(&id, acx)),
            CardCmd::CancelDelivery(id) => {
                self.area.update(cx, |a, acx| a.cancel_delivery(&id, acx));
            }
            CardCmd::ToggleExpand(id) => self.state.toggle_expanded(&id),
            CardCmd::ToggleEvidence(id) => self.state.toggle_evidence(&id),
            CardCmd::OpenFile { path, line } => self.open_file(path, line, cx),
            CardCmd::OpenDiff(id) => self.open_diff(id, cx),
            CardCmd::Escape(id) => self.escape(id, cx),
            CardCmd::Widen(id) => self.look.widen(&id),
            CardCmd::Press(shot) => self.look.press(shot),
            CardCmd::TogglePart { id, index } => self.toggle_part(id, index),
            CardCmd::OpenTicket(ticket) => {
                self.area.update(cx, |a, acx| a.open_ticket(&ticket, acx));
            }
            CardCmd::ShowSession(session) => self.open_live_session(session, cx),
            CardCmd::Focus(terminal) => self.focus_terminal(terminal, cx),
            CardCmd::Open(id) => self.open_card(id, cx),
        }
        cx.notify();
    }
}

impl Render for CardsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let listed = self.listed(cx);
        let tabs = self.render_tabs(!listed.is_empty(), cx);
        let body = self.render_body(&listed, &theme, window, cx);
        self.take_focus(window, cx);

        div()
            .id("cards-panel")
            .key_context("KilnPanel")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &ClosePanel, window, cx| this.close_panel(window, cx)))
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
