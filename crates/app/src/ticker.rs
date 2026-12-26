//! The status bar (8.2, 19.1): the one strip along the bottom of a window's terminal area. From
//! the left: the focused terminal's folder, branch and Working Doc; the card button, which names
//! what needs you most ([`crate::ticker_model`]); and usage ([`crate::status_bar_model`]), in
//! groups with a rule between them. A click on the tokens or models grows the usage table
//! ([`crate::usage_panel`]). After the terminal's buttons, the check button says how the Session's
//! last test run went and grows its log ([`crate::checks_panel`]). The card button grows the card
//! panel out of itself and pulses when something new arrives. The bar is there while the window
//! has a terminal or anything to say. When the bar is narrow the least important parts drop.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, Bounds, ClickEvent, Context, CursorStyle, Div, Entity, FocusHandle,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, Render, SharedString, Window, canvas, deferred, div, prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{ActiveTheme, Icon, IconNamed, Selectable as _, Sizable as _};
use kiln_core::session::Binding;
use kiln_core::settings::{DEFAULT_STATUS_BAR_TEXT, STATUS_BAR_TEXT_MAX, STATUS_BAR_TEXT_MIN};
use kiln_core::terminal::TerminalId;
use kiln_core::time::OffsetDateTime;
use kiln_core::windows::WindowId;

use crate::accounts_model::colour;
use crate::activity_feed::ActivityFeed;
use crate::app::DIVIDER_STRETCH;
use crate::bar_menu::{BarItem, BarMenu, MenuEntry, on_menu};
use crate::cards_panel::CardsPanel;
use crate::checks_panel::{self, CHECKS_WIDTH, ChecksPanel, RunEnds};
use crate::live_card::{FRESH_LABEL, fresh_suggestion};
use crate::motion::{IconSwap, grow, pulse, rubber_clamp, settle};
use crate::processes_panel::{PROCESSES_WIDTH, ProcessesPanel, button_label};
use crate::start_box::account_label;
use crate::status_bar_model::{
    self, Group, ITEMS, Level, RESET_PRIORITY, Segment, SegmentKey, Tone, fit, level,
};
use crate::terminal_area::{AreaEvent, TerminalArea, doc_target};
use crate::terminal_header::Header;
use crate::ticker_model::{Arrivals, CardButton, TickerAction, TickerItem, card_button};
use crate::tokens::{self, HIT_TARGET, radius, space};
use crate::ui::{Pulses, paint_probe};
use crate::usage_panel::{USAGE_WIDTH, UsagePanel};

/// Height of the strip: a row of buttons as tall as the hit target, and its border.
const STRIP_HEIGHT: f32 = 32.0;
const HANDLE_HEIGHT: f32 = 4.0;
/// Least room between the card panel and the ends of the strip.
const PANEL_MARGIN: f32 = 8.0;
/// How often the time until a limit resets is redrawn.
const COUNTDOWN_EVERY: Duration = Duration::from_secs(30);
/// Estimated width of one character of the bar's text, for deciding what fits.
const CHAR_WIDTH: f32 = 6.2;
const METER_WIDTH: f32 = 72.0;
const METER_HEIGHT: f32 = 6.0;
const BOX_HEIGHT: f32 = 22.0;
/// The check button goes after the usage figures and before the Ticket buttons.
const CHECKS_PRIORITY: u8 = 150;
/// The Activity button drops just before the check button.
const ACTIVITY_PRIORITY: u8 = CHECKS_PRIORITY - 1;
/// Its scope goes first, then the changed count: both before the reset times.
const SCOPE_PRIORITY: u8 = RESET_PRIORITY - 2;
const CHANGED_PRIORITY: u8 = RESET_PRIORITY - 1;
const ICON_WIDTH: f32 = 16.0;

/// The focused terminal's buttons at the left of the bar, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Ticket,
    Link,
    DocSource,
    Doc,
    /// What all Sessions left running; not about the focused terminal.
    Running,
}

impl Place {
    /// See [`status_bar_model::SegmentKey::priority`]. The buttons are the only way to their
    /// actions, so they outlast the usage figures.
    fn priority(self) -> u8 {
        match self {
            Self::Doc => 210,
            Self::Running => 207,
            Self::Ticket => 206,
            Self::DocSource => 205,
            Self::Link => 204,
        }
    }
}

/// What the bar shows about the focused terminal.
struct Focused {
    id: TerminalId,
    header: Header,
    /// Its Session's ID and Ticket binding, with the label of the Ticket button.
    session: Option<(String, Binding, String)>,
    claude: bool,
}

pub struct Ticker {
    area: Entity<TerminalArea>,
    window: WindowId,
    cards_panel: Entity<CardsPanel>,
    /// Where the strip and its buttons were last painted, so the panel can grow out of one.
    bounds: Rc<RefCell<HashMap<SharedString, Bounds<Pixels>>>>,
    arrivals: Arrivals,
    pulses: Pulses,
    usage: Entity<UsagePanel>,
    /// The part of the bar that last opened the usage table: it hangs from there.
    opener: &'static str,
    checks: Entity<ChecksPanel>,
    processes: Entity<ProcessesPanel>,
    /// The activity log of this window, which the Activity button opens.
    feed: Entity<ActivityFeed>,
    run_ends: RunEnds,
    /// The account of the Session focused last, whose figures a shell or file leaves standing.
    account: RefCell<Option<String>>,
    resize: Option<Resize>,
    resize_over: f32,
    menu: Entity<BarMenu>,
    item_focus: HashMap<&'static str, FocusHandle>,
}

#[derive(Debug, Clone, Copy)]
struct Resize {
    from_y: Pixels,
    from_height: f32,
    from_size: u32,
    size: u32,
}

/// The width of the edge in an account's colour.
const EDGE_WIDTH: f32 = 3.0;

/// The parts of the bar that open the usage table.
const TOKENS: &str = "usage-tokens";
const MODELS: &str = "usage-models";
/// The key of the usage section in `bounds`.
const USAGE: &str = "usage";
/// The key of the "running" button in `bounds`.
const RUNNING: &str = "running";
/// The check button, which opens its log.
const CHECKS: &str = "checks";
/// The Activity button.
const ACTIVITY: &str = "activity";

/// The card button, which the panel grows out of.
const CARDS: &str = "cards";

/// The key of the strip itself in `bounds`.
const STRIP: &str = "strip";
const RESIZE: &str = "status-resize";

/// Records where the parent, which must be `relative()`, was painted.
pub(crate) fn measure(
    bounds: &Rc<RefCell<HashMap<SharedString, Bounds<Pixels>>>>,
    key: SharedString,
) -> impl IntoElement {
    let bounds = bounds.clone();
    canvas(
        move |b, _, _| {
            bounds.borrow_mut().insert(key, b);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// How far from the strip's left edge a panel opened from a chip at `chip` starts: under its
/// left edge, pulled back so that it stays inside the strip.
fn panel_left(chip: f32, strip_left: f32, strip_width: f32, panel_width: f32) -> f32 {
    let most = (strip_width - panel_width - PANEL_MARGIN).max(PANEL_MARGIN);
    (chip - strip_left).clamp(PANEL_MARGIN, most)
}

impl Ticker {
    pub fn new(
        area: Entity<TerminalArea>,
        window: WindowId,
        cards_panel: Entity<CardsPanel>,
        feed: Entity<ActivityFeed>,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&area, |_, _, cx| cx.notify()).detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(COUNTDOWN_EVERY).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        let bounds: Rc<RefCell<HashMap<SharedString, Bounds<Pixels>>>> = Rc::default();
        let openers = bounds.clone();
        let on_opener = Box::new(move |at| {
            let bounds = openers.borrow();
            [TOKENS, MODELS]
                .iter()
                .any(|key| bounds.get(*key).is_some_and(|b| b.contains(&at)))
        });
        let usage = cx.new(|cx| UsagePanel::new(area.clone(), window, on_opener, cx));
        cx.observe(&usage, |_, _, cx| cx.notify()).detach();
        let openers = bounds.clone();
        let on_button = Box::new(move |at| {
            openers
                .borrow()
                .get(CHECKS)
                .is_some_and(|b| b.contains(&at))
        });
        let checks = cx.new(|cx| ChecksPanel::new(area.clone(), window, on_button, cx));
        cx.observe(&checks, |_, _, cx| cx.notify()).detach();
        cx.observe(&feed, |_, _, cx| cx.notify()).detach();
        let openers = bounds.clone();
        let on_running = Box::new(move |at| {
            openers
                .borrow()
                .get(RUNNING)
                .is_some_and(|b| b.contains(&at))
        });
        let processes = cx.new(|cx| ProcessesPanel::new(area.clone(), window, on_running, win, cx));
        cx.observe(&processes, |_, _, cx| cx.notify()).detach();
        let menu = cx.new(BarMenu::new);
        cx.observe(&menu, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&menu, |this, _, entry: &MenuEntry, cx| {
            let entry = entry.clone();
            this.area
                .update(cx, |_, cx| cx.emit(AreaEvent::BarChoice(entry)));
        })
        .detach();
        Self {
            menu,
            item_focus: ITEMS
                .iter()
                .map(|&(name, _)| (name, cx.focus_handle().tab_index(0).tab_stop(true)))
                .collect(),
            processes,
            feed,
            checks,
            run_ends: RunEnds::default(),
            account: RefCell::default(),
            resize: None,
            resize_over: 0.0,
            usage,
            opener: TOKENS,
            area,
            window,
            cards_panel,
            bounds,
            arrivals: Arrivals::default(),
            pulses: Pulses::default(),
        }
    }

    /// Where the panel grown from chip `id` starts, from the strip's left edge.
    pub fn anchor(&self, id: &str, width: f32) -> Option<f32> {
        self.anchor_of(id, width)
    }

    fn anchor_of(&self, id: &str, width: f32) -> Option<f32> {
        let bounds = self.bounds.borrow();
        let (chip, strip) = (bounds.get(id)?, bounds.get(STRIP)?);
        Some(panel_left(
            chip.left().as_f32(),
            strip.left().as_f32(),
            strip.size.width.as_f32(),
            width,
        ))
    }

    /// The usage table of this window.
    pub fn usage_panel(&self) -> &Entity<UsagePanel> {
        &self.usage
    }

    /// The check log of this window.
    pub fn checks_panel(&self) -> &Entity<ChecksPanel> {
        &self.checks
    }

    /// The list of what was left running, of this window.
    pub fn processes_panel(&self) -> &Entity<ProcessesPanel> {
        &self.processes
    }

    /// Closes the list of processes: another panel of the bar is opening.
    fn close_processes(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.processes.update(cx, |p, pcx| {
            if p.is_open() {
                p.dismiss(window, pcx);
            }
        });
    }

    /// Where a part of the bar was last painted.
    #[cfg(test)]
    pub fn painted(&self, key: &str) -> Option<Bounds<Pixels>> {
        self.bounds.borrow().get(key).copied()
    }

    fn size(&self, cx: &gpui::App) -> u32 {
        self.resize
            .map_or_else(|| self.area.read(cx).status_bar_text(), |r| r.size)
    }

    fn save_size(&self, size: u32, cx: &mut Context<Self>) {
        self.area
            .update(cx, |_, acx| acx.emit(AreaEvent::StatusBarText(size)));
    }

    fn start_resize(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        self.resize_over = 0.0;
        if ev.click_count == 2 {
            self.resize = None;
            self.save_size(DEFAULT_STATUS_BAR_TEXT, cx);
        } else {
            let size = self.size(cx);
            self.resize = Some(Resize {
                from_y: ev.position.y,
                from_height: strip_height(size),
                from_size: size,
                size,
            });
        }
        cx.notify();
    }

    fn drag_resize(&mut self, y: Pixels, cx: &mut Context<Self>) {
        if let Some(resize) = &mut self.resize {
            let height = resize.from_height + (resize.from_y - y).as_f32();
            let size = text_for_height(height);
            let over = stretch(height);
            if size != resize.size || (over - self.resize_over).abs() > f32::EPSILON {
                resize.size = size;
                self.resize_over = over;
                cx.notify();
            }
        }
    }

    fn end_resize(&mut self, cx: &mut Context<Self>) {
        if let Some(resize) = self.resize.take() {
            self.resize_over = 0.0;
            if resize.size != resize.from_size {
                self.save_size(resize.size, cx);
            }
            cx.notify();
        }
    }

    /// The focused pane's terminal; `None` when its tab is a document, diff or file.
    ///
    /// At `let header = …`: Until the first poll, the folder the shell was started in.
    fn focused(&self, cx: &gpui::App) -> Option<Focused> {
        let area = self.area.read(cx);
        let layout = area.windows().layout(self.window)?;
        let pane = layout.pane(layout.focus())?;
        let id = pane.tabs.get(pane.active)?.terminal;
        let handle = area.view(id)?.read(cx).handle();
        let header = area.header(id).cloned().unwrap_or_else(|| Header {
            folder: handle.spec().cwd.clone(),
            ..Header::default()
        });
        let session = area
            .chips()
            .into_iter()
            .find(|c| c.terminal == id)
            .map(|c| {
                let name = if c.title.is_empty() {
                    c.label
                } else {
                    format!("{}  {}", c.label, c.title)
                };
                (c.session, c.binding, name)
            });
        Some(Focused {
            id,
            header,
            session,
            claude: handle.runs_claude(),
        })
    }

    /// The usage section's parts now, for the focused terminal of this window.
    ///
    /// At `let attention = self.area.read(cx).attention();`: A cleared conversation's last reading
    /// is the old one's.
    pub fn segments(&self, cx: &gpui::App) -> Vec<Segment> {
        let focused = self.focused(cx);
        let area = self.area.read(cx);
        if let Some(f) = &focused
            && let Some((session, ..)) = &f.session
        {
            *self.account.borrow_mut() = area.session_account(f.id, session);
        }
        let account = self.account.borrow().clone();
        let total = area.usage();
        let report = total.of(account.as_deref());
        let session = focused
            .as_ref()
            .filter(|f| f.claude)
            .and_then(|f| f.session.as_ref())
            .map(|(session, ..)| session);
        let mut status = session.and_then(|s| total.statuses.get(s)).cloned();
        let attention = self.area.read(cx).attention();
        if session
            .and_then(|s| attention.get(s))
            .is_some_and(|a| a.cleared)
            && let Some(status) = &mut status
        {
            status.context_percentage = None;
        }
        let segments =
            status_bar_model::segments(&report, status.as_ref(), OffsetDateTime::now_utc());
        let further = area.settings().map(|s| s.accounts.clone());
        let Some(further) = further.filter(|a| !a.is_empty()) else {
            return status_bar_model::visible(segments, area.status_bar_hidden());
        };
        let (name, colour) = account_label(area.account_names(), &further, account.as_deref());
        status_bar_model::with_account(
            segments,
            area.status_bar_hidden(),
            Segment::account(name, colour),
        )
    }

    /// Whether the status bar item `name` is switched on.
    fn shows(&self, name: &str, cx: &gpui::App) -> bool {
        status_bar_model::is_shown(self.area.read(cx).status_bar_hidden(), name)
    }

    /// The check button's parts now, for the focused Claude Session of this window.
    pub fn check_label(&self, cx: &gpui::App) -> Option<checks_panel::Label> {
        if !self.shows("checks", cx) {
            return None;
        }
        let focused = self.focused(cx).filter(|f| f.claude)?;
        let (session, ..) = focused.session?;
        checks_panel::label(self.area.read(cx).digests().get(&session)?)
    }

    /// The items the strip shows now.
    pub fn items(&self, cx: &gpui::App) -> Vec<TickerItem> {
        self.area.read(cx).ticker_items()
    }

    /// What an item's action opens.
    pub fn perform(&mut self, action: TickerAction, cx: &mut Context<Self>) {
        let TickerAction::Open(target) = action;
        self.cards_panel
            .update(cx, |p, pcx| p.show(target, Some(CARDS), pcx));
    }
}

fn fit_fresh(widths: &[(u8, f32)], compact: f32, available: f32) -> (bool, Vec<bool>) {
    let full = fit(widths, available);
    if full.iter().all(|shown| *shown) {
        return (false, full);
    }
    let mut widths = widths.to_vec();
    if let Some(last) = widths.last_mut() {
        last.1 = compact;
    }
    (true, fit(&widths, available))
}

/// The text of one of the focused terminal's buttons, `None` when it is not there.
fn place_label(place: Place, f: &Focused) -> Option<String> {
    let header = &f.header;
    let bound = f
        .session
        .as_ref()
        .filter(|(_, binding, _)| doc_target(binding).is_some());
    match place {
        Place::Running => None,
        Place::Ticket => bound.map(|(.., name)| name.clone()),
        Place::Link => bound.and_then(|(_, binding, _)| match binding {
            Binding::External { url, .. } if crate::markdown::safe_url(url) => {
                Some("Open link".to_owned())
            }
            _ => None,
        }),
        Place::DocSource => bound
            .and(header.html_doc.as_ref())
            .map(|_| "Open as file".to_owned()),
        Place::Doc => bound.map(|_| {
            if header.has_doc {
                "Working Doc".to_owned()
            } else {
                "Create Working Doc".to_owned()
            }
        }),
    }
}

/// Longest a Ticket name may get.
const PLACE_MAX: f32 = 220.0;

fn scale(size: u32) -> f32 {
    #[allow(clippy::cast_precision_loss, reason = "a text size")]
    let size = size as f32;
    size / DEFAULT_STATUS_BAR_TEXT as f32
}

pub fn strip_height(text: u32) -> f32 {
    STRIP_HEIGHT * scale(text)
}

pub fn meter_width(text: u32) -> f32 {
    METER_WIDTH * scale(text)
}

fn text_for_height(height: f32) -> u32 {
    let size = height * DEFAULT_STATUS_BAR_TEXT as f32 / STRIP_HEIGHT;
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to a text size before the cast"
    )]
    let size = size
        .round()
        .clamp(STATUS_BAR_TEXT_MIN as f32, STATUS_BAR_TEXT_MAX as f32) as u32;
    size
}

fn stretch(height: f32) -> f32 {
    let (min, max) = (
        strip_height(STATUS_BAR_TEXT_MIN),
        strip_height(STATUS_BAR_TEXT_MAX),
    );
    rubber_clamp(height, min, max, DIVIDER_STRETCH) - height.clamp(min, max)
}

pub(crate) fn button_height(size: u32) -> Pixels {
    HIT_TARGET * scale(size).max(1.0)
}

fn icon_side(size: u32) -> Pixels {
    px(ICON_WIDTH * scale(size))
}

pub(crate) fn bar_content(size: u32, icon: Option<Icon>, label: Option<SharedString>) -> Div {
    #[allow(clippy::cast_precision_loss, reason = "a text size")]
    let text = px(size as f32);
    div()
        .flex()
        .items_center()
        .gap(space::XS)
        .min_w_0()
        .whitespace_nowrap()
        .text_size(text)
        .children(icon.map(|icon| icon.size(icon_side(size))))
        .children(label.map(|label| {
            div()
                .min_w_0()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(label)
        }))
}

fn text_width(text: &str, size: u32) -> f32 {
    // Display-sized counts.
    #[allow(clippy::cast_precision_loss)]
    let chars = text.chars().count() as f32;
    chars * CHAR_WIDTH * scale(size)
}

impl Ticker {
    /// A button with an action of the focused terminal's Session. The folder and branch are on
    /// the line above the terminal.
    fn render_place(&self, place: Place, label: String, f: &Focused, size: u32) -> AnyElement {
        let id = f.id.0;
        let key = SharedString::from(format!("status-{place:?}-{id}"));
        let button = Button::new(key)
            .xsmall()
            .h(button_height(size))
            .max_w(px(PLACE_MAX * scale(size)));
        let button = if place == Place::Doc {
            button.outline()
        } else {
            button.ghost()
        };
        let binding = f.session.as_ref().map(|(_, binding, _)| binding.clone());
        let html = f.header.html_doc.clone();
        let window_id = self.window;
        let area = self.area.clone();
        let label = SharedString::from(label);
        button
            .child(bar_content(size, None, Some(label.clone())))
            .accessibility_label(label)
            .on_click(move |_: &ClickEvent, _, cx| {
                let Some(binding) = binding.clone() else {
                    return;
                };
                let html = html.clone();
                if let (Place::Link, Binding::External { url, .. }) = (place, &binding) {
                    return cx.open_url(url);
                }
                area.update(cx, |a, acx| match place {
                    Place::Ticket => match &binding {
                        Binding::Ticket(ticket) => a.open_ticket(ticket, acx),
                        Binding::External { id, url } => {
                            if let Err(e) = a.open_external_stub(id, url) {
                                a.set_notice(format!("Stub: {e}"), acx);
                            }
                        }
                        Binding::Scratch => {}
                    },
                    Place::DocSource => {
                        if let Some(path) = &html
                            && let Err(e) = a.open_file(path, acx)
                        {
                            a.set_notice(format!("Working Doc: {e}"), acx);
                        }
                    }
                    Place::Doc => {
                        if let Some(target) = doc_target(&binding)
                            && let Err(e) = a.open_working_doc(window_id, &target, true, acx)
                        {
                            a.set_notice(format!("Working Doc: {e}"), acx);
                        }
                    }
                    Place::Link | Place::Running => {}
                });
            })
            .into_any_element()
    }
}

pub(crate) fn meter_bar(
    p: u32,
    width: f32,
    height: f32,
    theme: &gpui_component::Theme,
) -> impl IntoElement {
    let color = match level(p) {
        Level::Normal => theme.success,
        Level::Warning => theme.warning,
        Level::Danger => theme.danger,
    };
    // Over the limit reads as full.
    #[allow(clippy::cast_precision_loss)]
    let filled = width * p.min(100) as f32 / 100.0;
    div()
        .flex_none()
        .w(px(width))
        .h(px(height))
        .rounded_full()
        .bg(theme.border)
        .child(div().h_full().w(px(filled)).rounded_full().bg(color))
}

/// At `let at = if boxed { 1 } else { parts.len() };`: In a box the meter is between the label and
/// the percentage.
fn render_segment(
    segment: &Segment,
    reset: bool,
    size: u32,
    theme: &gpui_component::Theme,
) -> AnyElement {
    let text_color = tokens::status_bar(segment.key.tone(segment.level), theme);
    let boxed = segment.key.boxed();
    let dark = theme.mode.is_dark();
    let edge = segment.colour.as_deref().and_then(|c| colour(c, dark));
    let mut parts: Vec<AnyElement> = segment
        .parts
        .iter()
        .enumerate()
        .map(|(i, part)| {
            div()
                .id(SharedString::from(format!("usage-{:?}-{i}", segment.key)))
                .when_some(part.model, |d, tone| {
                    d.text_color(tokens::status_bar(tone, theme))
                })
                .when_some(part.tooltip.clone(), |d, tip| {
                    d.tooltip(move |window, cx| {
                        gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                    })
                })
                .child(part.text.clone())
                .into_any_element()
        })
        .collect();
    if let Some(edge) = edge {
        let edge = div()
            .flex_none()
            .w(px(EDGE_WIDTH))
            .h(px(METER_HEIGHT * 2.0 * scale(size)))
            .bg(edge);
        parts.insert(0, edge.into_any_element());
    }
    if let Some(p) = segment.meter {
        let at = if boxed { 1 } else { parts.len() };
        let meter = meter_bar(p, meter_width(size), METER_HEIGHT * scale(size), theme);
        parts.insert(at.min(parts.len()), meter.into_any_element());
    }
    for at in (1..=rules_within(segment)).rev() {
        parts.insert(
            at,
            div()
                .flex_none()
                .w(px(1.0))
                .h(px(METER_HEIGHT * 2.0 * scale(size)))
                .bg(theme.border)
                .into_any_element(),
        );
    }
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(space::XS)
        .whitespace_nowrap()
        .text_color(text_color)
        .when(boxed, |d| {
            d.h(px(BOX_HEIGHT * scale(size)))
                .px(space::XS)
                .border_1()
                .border_color(theme.border)
                .rounded(radius::MD)
        })
        .children(parts)
        .children(
            segment
                .reset
                .clone()
                .filter(|_| reset)
                .map(|text| div().text_color(theme.muted_foreground).child(text)),
        )
        .into_any_element()
}

/// The thin rules between a segment's parts: the token counts have them.
fn rules_within(s: &Segment) -> usize {
    match s.key {
        SegmentKey::TokensToday => s.parts.len().saturating_sub(1),
        _ => 0,
    }
}

/// The width a segment takes without its reset time, its gap included.
///
/// At `SegmentKey::TokensToday | SegmentKey::Models => …`: The button round the group.
fn segment_width(s: &Segment, size: u32) -> f32 {
    let inner = space::XS.as_f32();
    let parts: f32 = s
        .parts
        .iter()
        .map(|p| text_width(&p.text, size) + inner)
        .sum();
    let meter = s.meter.map_or(0.0, |_| meter_width(size) + inner);
    let frame = match s.key {
        k if k.boxed() => 2.0 * inner + 2.0,
        SegmentKey::TokensToday | SegmentKey::Models => 2.0 * inner + 2.0,
        _ => 0.0,
    };
    // At most two rules.
    #[allow(clippy::cast_precision_loss)]
    let rules = rules_within(s) as f32 * (1.0 + inner);
    let edge = s.colour.as_ref().map_or(0.0, |_| EDGE_WIDTH + inner);
    parts + rules + meter + edge + frame + space::SM.as_f32() - inner
}

impl Ticker {
    /// The groups that show anything, a thin rule between them.
    fn render_usage(
        &self,
        shown: &[(&Segment, bool)],
        mut fresh: Option<AnyElement>,
        theme: &gpui_component::Theme,
        size: u32,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let open = self.usage.read(cx).is_open();
        let mut out = Vec::new();
        for group in shown.chunk_by(|a, b| a.0.key.group() == b.0.key.group()) {
            if !out.is_empty() {
                out.push(
                    div()
                        .flex_none()
                        .w(px(1.0))
                        .h(px(BOX_HEIGHT * scale(size)))
                        .bg(theme.border)
                        .into_any_element(),
                );
            }
            let items = group
                .iter()
                .map(|(s, reset)| render_segment(s, *reset, size, theme));
            let item = group[0].0.key.item();
            let (key, name): (&'static str, _) = match group[0].0.key.group() {
                Group::Tokens => (TOKENS, "Tokens today: show the usage table"),
                Group::Models => (MODELS, "The focused Session's model: show the usage table"),
                Group::Limits | Group::Spend | Group::Rest => {
                    for (item, (s, _)) in items.zip(group) {
                        out.push(match s.key.item() {
                            Some(name) => self.render_item(name, item, cx),
                            None => item,
                        });
                        if s.key == SegmentKey::Context {
                            out.extend(fresh.take());
                        }
                    }
                    continue;
                }
            };
            let hover = theme.border;
            let button = div()
                .id(key)
                .role(gpui::accesskit::Role::Button)
                .aria_label(name)
                .relative()
                .flex_none()
                .flex()
                .items_center()
                .h(button_height(size))
                .px(space::XS)
                .rounded(radius::MD)
                .border_1()
                .border_color(if open {
                    theme.primary
                } else {
                    gpui::transparent_black()
                })
                .cursor_pointer()
                .hover(move |d| d.bg(hover))
                .tab_index(0)
                .focus_visible(|d| d.border_color(theme.ring))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.checks.update(cx, |p, pcx| {
                        if p.is_open() {
                            p.dismiss(window, pcx);
                        }
                    });
                    this.feed.update(cx, |f, fcx| {
                        if f.is_open() {
                            f.dismiss(window, fcx);
                        }
                    });
                    this.close_processes(window, cx);
                    if !this.usage.read(cx).is_open() {
                        this.opener = key;
                    }
                    this.usage.update(cx, |p, pcx| p.toggle(window, pcx));
                }))
                .children(items)
                .child(measure(&self.bounds, key.into()));
            out.push(match item {
                Some(item) => self
                    .with_menu(button, Some(item), key, cx)
                    .into_any_element(),
                None => button.into_any_element(),
            });
        }
        out
    }

    fn with_menu<E: InteractiveElement>(
        &self,
        element: E,
        item: Option<&'static str>,
        key: &'static str,
        cx: &Context<Self>,
    ) -> E {
        let view = cx.weak_entity();
        on_menu(element, move |at, window, cx| {
            let _ = view.update(cx, |this, cx| this.open_menu(item, key, at, window, cx));
        })
    }

    fn open_menu(
        &mut self,
        item: Option<&'static str>,
        key: &str,
        at: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(settings) = self.area.read(cx).settings() else {
            return;
        };
        let at = at.unwrap_or_else(|| {
            self.bounds
                .borrow()
                .get(key)
                .map(|b| b.origin)
                .unwrap_or_default()
        });
        self.menu.update(cx, |menu, cx| {
            menu.open(item.map(BarItem::Status), false, at, settings, window, cx);
        });
    }

    /// A figure of the bar as a tab stop with its own list.
    fn render_item(
        &self,
        name: &'static str,
        figure: AnyElement,
        cx: &Context<Self>,
    ) -> AnyElement {
        let ring = cx.theme().ring;
        let item = div()
            .id(name)
            .relative()
            .flex_none()
            .m(px(-1.0))
            .border_1()
            .border_color(gpui::transparent_black())
            .rounded(radius::MD)
            .track_focus(&self.item_focus[name])
            .focus_visible(move |d| d.border_color(ring))
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .child(figure)
            .child(measure(&self.bounds, name.into()));
        self.with_menu(item, Some(name), name, cx)
            .into_any_element()
    }
}

impl Ticker {
    /// The check button of `session`, with the parts of its label there is room for.
    fn render_checks(
        &self,
        label: &checks_panel::Label,
        session: String,
        scope: bool,
        changed: bool,
        size: u32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let open = self.checks.read(cx).is_open();
        let full = SharedString::from(label.text(true, true));
        let hover = theme.border;
        let pulses = self.pulses.count(&format!("{CHECKS}:{session}"));
        let icon = IconSwap::new(
            SharedString::from(format!("checks-icon-{session}")),
            SharedIcon(label.mark.icon()),
        )
        .color(label.mark.color(&theme))
        .size(icon_side(size));
        #[allow(clippy::cast_precision_loss, reason = "a text size")]
        let text = px(size as f32);
        let button = div()
            .id(CHECKS)
            .role(gpui::accesskit::Role::Button)
            .aria_label(full.clone())
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .gap(space::XS)
            .h(button_height(size))
            .px(space::SM)
            .rounded(radius::MD)
            .border_1()
            .border_color(if open {
                theme.primary
            } else {
                gpui::transparent_black()
            })
            .whitespace_nowrap()
            .text_size(text)
            .when(label.muted, |d| d.text_color(theme.muted_foreground))
            .cursor_pointer()
            .hover(move |d| d.bg(hover))
            .tab_index(0)
            .focus_visible(|d| d.border_color(theme.ring))
            .tooltip(move |window, cx| {
                gpui_component::tooltip::Tooltip::new(full.clone()).build(window, cx)
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.usage.update(cx, |p, pcx| {
                    if p.is_open() {
                        p.dismiss(window, pcx);
                    }
                });
                this.feed.update(cx, |f, fcx| {
                    if f.is_open() {
                        f.dismiss(window, fcx);
                    }
                });
                this.close_processes(window, cx);
                let session = session.clone();
                this.checks
                    .update(cx, |p, pcx| p.toggle(session, window, pcx));
            }))
            .child(icon)
            .child(label.text(scope, changed))
            .child(measure(&self.bounds, CHECKS.into()))
            .children(pulse("checks-pulse", pulses, theme.primary));
        self.with_menu(button, Some(CHECKS), CHECKS, cx)
            .into_any_element()
    }
}

impl Ticker {
    /// The one card button, always there: it opens the card panel on what is most urgent, and
    /// closes it.
    fn render_cards_button(
        &self,
        card: CardButton,
        size: u32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let panel = self.cards_panel.read(cx);
        let open = panel.is_open(cx) && panel.origin() == Some(CARDS);
        let CardButton {
            text,
            name,
            emphasis,
            target,
        } = card;
        let button = Button::new(CARDS)
            .small()
            .h(button_height(size))
            .child(bar_content(
                size,
                Some(Icon::empty().path("icons/inbox.svg")),
                text.clone().map(SharedString::from),
            ))
            .selected(open)
            .tooltip(name.clone())
            .accessibility_label(name)
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.cards_panel.update(cx, |p, pcx| {
                    if !p.close_from(CARDS, window, pcx) {
                        p.show(target, Some(CARDS), pcx);
                    }
                });
            }));
        let button = if emphasis {
            button.primary()
        } else {
            button.outline()
        };
        let button = match text {
            Some(_) => button.when(!emphasis, |b| {
                b.text_color(tokens::status_bar(Tone::Status, &theme))
            }),
            None => button.w(button_height(size)).px_0(),
        };
        let holder = div()
            .relative()
            .child(button)
            .child(measure(&self.bounds, CARDS.into()))
            .children(pulse(
                "cards-pulse",
                self.pulses.count(CARDS),
                theme.primary,
            ));
        div()
            .flex_none()
            .pl(space::SM)
            .child(self.with_menu(holder, Some(CARDS), CARDS, cx))
            .into_any_element()
    }

    /// Opens the activity log, and closes it again.
    fn render_activity(&self, size: u32, cx: &mut Context<Self>) -> AnyElement {
        let button = Button::new(ACTIVITY)
            .ghost()
            .small()
            .w(button_height(size))
            .h(button_height(size))
            .px_0()
            .child(bar_content(
                size,
                Some(Icon::empty().path("icons/history.svg")),
                None,
            ))
            .selected(self.feed.read(cx).is_open())
            .tooltip("Activity")
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.usage.update(cx, |p, pcx| {
                    if p.is_open() {
                        p.dismiss(window, pcx);
                    }
                });
                this.checks.update(cx, |p, pcx| {
                    if p.is_open() {
                        p.dismiss(window, pcx);
                    }
                });
                this.close_processes(window, cx);
                this.feed.update(cx, |f, fcx| f.toggle(window, fcx));
            }));
        let holder = div()
            .relative()
            .flex_none()
            .child(button)
            .child(measure(&self.bounds, ACTIVITY.into()));
        self.with_menu(holder, Some(ACTIVITY), ACTIVITY, cx)
            .into_any_element()
    }
}

impl Ticker {
    /// Opens the list of what was left running, and closes it again.
    fn render_running(&self, label: String, size: u32, cx: &mut Context<Self>) -> AnyElement {
        let label = SharedString::from(label);
        let button = Button::new(RUNNING)
            .ghost()
            .small()
            .h(button_height(size))
            .child(bar_content(size, None, Some(label.clone())))
            .accessibility_label(label)
            .selected(self.processes.read(cx).is_open())
            .tooltip("What the Sessions left running")
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.usage.update(cx, |p, pcx| {
                    if p.is_open() {
                        p.dismiss(window, pcx);
                    }
                });
                this.checks.update(cx, |p, pcx| {
                    if p.is_open() {
                        p.dismiss(window, pcx);
                    }
                });
                this.feed.update(cx, |f, fcx| {
                    if f.is_open() {
                        f.dismiss(window, fcx);
                    }
                });
                this.processes.update(cx, |p, pcx| p.toggle(window, pcx));
            }));
        let holder = div()
            .relative()
            .flex_none()
            .child(button)
            .child(measure(&self.bounds, RUNNING.into()));
        self.with_menu(holder, Some(RUNNING), RUNNING, cx)
            .into_any_element()
    }
}

/// An icon by its asset path.
struct SharedIcon(SharedString);

impl IconNamed for SharedIcon {
    fn path(self) -> SharedString {
        self.0
    }
}

impl Render for Ticker {
    /// At `let mut places: Vec<(Place, String)> = …`: What fits beside the card button, from the
    /// width the bar had when last painted.
    ///
    /// At `let log_left = self.anchor_of(CHECKS, …`: Where the log hangs, from the last paint.
    ///
    /// At `let left_of = self.anchor_of(self.opener, …`: Where the table hangs, from the last
    /// paint.
    ///
    /// At `for key in [TOKENS, MODELS]`: A group that is not painted any more must not be found
    /// where it was.
    ///
    /// At `if old.is_none_or(|o| o.size.width != …`: What fits was decided with the old width: draw
    /// again.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(keys) = self.area.read(cx).chip_keys()
            && !self.arrivals.update(keys).is_empty()
        {
            self.pulses.fire(CARDS);
        }
        for session in self.run_ends.update(self.area.read(cx).digests()) {
            self.pulses.fire(format!("{CHECKS}:{session}"));
        }
        let card = card_button(&self.items(cx));
        let focused = self.focused(cx);
        let check = self.check_label(cx).zip(
            focused
                .as_ref()
                .and_then(|f| Some(f.session.as_ref()?.0.clone())),
        );
        let segments = self.segments(cx);
        let fresh = focused
            .as_ref()
            .and_then(|f| Some(f.session.as_ref()?.0.clone()))
            .and_then(|s| Some((self.area.read(cx).fresh_offer(&s)?, s)))
            .filter(|_| segments.iter().any(|s| s.key == SegmentKey::Context));
        let activity = self.shows("activity", cx)
            && focused.as_ref().is_some_and(|f| f.claude)
            && self.feed.read(cx).has_steps(cx);
        let open = self.usage.read(cx).is_open();
        let log_open = self.checks.read(cx).is_open();
        let running = button_label(self.area.read(cx).left_running().count())
            .filter(|_| self.shows("running", cx));
        let list_open = self.processes.read(cx).is_open();
        let theme = cx.theme().clone();
        let size = self.size(cx);
        let height = button_height(size).as_f32();

        let mut places: Vec<(Place, String)> = focused.as_ref().map_or_else(Vec::new, |f| {
            [Place::Ticket, Place::Link, Place::DocSource, Place::Doc]
                .into_iter()
                .filter_map(|p| Some((p, place_label(p, f)?)))
                .collect()
        });
        places.extend(running.map(|label| (Place::Running, label)));
        let gap = space::SM.as_f32();
        let widths: Vec<(u8, f32)> = places
            .iter()
            .map(|(p, text)| {
                let width = (text_width(text, size) + 2.0 * gap).min(PLACE_MAX * scale(size));
                (p.priority(), width + gap)
            })
            .chain(
                segments
                    .iter()
                    .map(|s| (s.key.priority(), segment_width(s, size))),
            )
            .chain(segments.iter().map(|s| {
                let width = s.reset.as_ref().map_or(0.0, |r| text_width(r, size));
                (RESET_PRIORITY, width + space::XS.as_f32())
            }))
            .chain(activity.then_some((ACTIVITY_PRIORITY, height + gap)))
            .chain(check.iter().flat_map(|(label, _)| {
                let part = |p: &Option<String>| p.as_ref().map_or(0.0, |t| text_width(t, size));
                let stale = label
                    .changed
                    .as_ref()
                    .map_or(0.0, |_| text_width(checks_panel::STALE_SHORT, size));
                let button =
                    text_width(&label.result, size) + stale + icon_side(size).as_f32() + 3.0 * gap;
                [
                    (CHECKS_PRIORITY, button),
                    (SCOPE_PRIORITY, part(&label.scope) + space::XS.as_f32()),
                    (CHANGED_PRIORITY, (part(&label.changed) - stale).max(0.0)),
                ]
            }))
            .chain(fresh.iter().map(|_| {
                let width = text_width(FRESH_LABEL, size) + height + 4.0 * gap;
                (SegmentKey::Context.priority(), width)
            }))
            .collect();
        let mut groups: Vec<Group> = segments.iter().map(|s| s.key.group()).collect();
        groups.dedup();
        #[allow(clippy::cast_precision_loss)]
        let rules = groups.len().saturating_sub(1) as f32 * (gap + 1.0);
        let width = self
            .bounds
            .borrow()
            .get(STRIP)
            .map_or(f32::MAX, |b| b.size.width.as_f32());
        let button_width = card.text.as_ref().map_or(height, |t| {
            text_width(t, size) + icon_side(size).as_f32() + 4.0 * gap
        });
        let available = width - (button_width + gap) - 3.0 * gap - rules;
        let (compact, shown) = if fresh.is_some() {
            fit_fresh(&widths, 2.0 * height + gap, available)
        } else {
            (false, fit(&widths, available))
        };
        let (place_shown, shown) = shown.split_at(places.len());
        let (segment_shown, shown) = shown.split_at(segments.len());
        let (reset_shown, shown) = shown.split_at(segments.len());
        let (activity_shown, shown) = shown.split_at(usize::from(activity));
        let (check_shown, fresh_shown) = shown.split_at(if check.is_some() { 3 } else { 0 });
        let fresh = fresh
            .filter(|_| fresh_shown == [true])
            .map(|(offer, session)| {
                let area = &self.area;
                fresh_suggestion(
                    "bar",
                    &session,
                    offer,
                    area,
                    self.window,
                    compact,
                    Some(size),
                )
                .into_any_element()
            });

        let cluster = || {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(space::SM)
                .px(space::SM)
        };
        let mut running = None;
        let mut left: Vec<AnyElement> = Vec::new();
        for ((place, label), shown) in places.into_iter().zip(place_shown) {
            match &focused {
                _ if !*shown => {}
                _ if place == Place::Running => running = Some(label),
                Some(f) => left.push(self.render_place(place, label, f, size)),
                None => {}
            }
        }
        let log_left = self.anchor_of(CHECKS, CHECKS_WIDTH);
        self.bounds.borrow_mut().remove(CHECKS);
        if let (Some((label, session)), [true, scope, changed]) = (check, check_shown) {
            left.push(self.render_checks(&label, session, *scope, *changed, size, cx));
        }
        self.bounds.borrow_mut().remove(ACTIVITY);
        if activity_shown == [true] {
            left.push(self.render_activity(size, cx));
        }
        let list_left = self.anchor_of(RUNNING, PROCESSES_WIDTH);
        self.bounds.borrow_mut().remove(RUNNING);
        if let Some(label) = running {
            left.push(self.render_running(label, size, cx));
        }
        let right: Vec<(&Segment, bool)> = segments
            .iter()
            .zip(segment_shown.iter().zip(reset_shown))
            .filter(|(_, (shown, _))| **shown)
            .map(|(s, (_, reset))| (s, *reset))
            .collect();
        let left_of = self.anchor_of(self.opener, USAGE_WIDTH);
        for key in [TOKENS, MODELS] {
            self.bounds.borrow_mut().remove(key);
        }
        let right = self.render_usage(&right, fresh, &theme, size, cx);
        let table = grow("usage-grow", open, true, self.usage.clone(), window, cx).map(|wipe| {
            let place = div().absolute().bottom_full();
            let place = match left_of {
                Some(x) => place.left(px(x)),
                None => place.right(space::SM),
            };
            deferred(place.child(wipe))
        });
        let log = grow(
            "checks-grow",
            log_open,
            true,
            self.checks.clone(),
            window,
            cx,
        )
        .map(|wipe| {
            let place = div().absolute().bottom_full();
            let place = match log_left {
                Some(x) => place.left(px(x)),
                None => place.left(space::SM),
            };
            deferred(place.child(wipe))
        });
        let list = grow(
            "processes-grow",
            list_open,
            true,
            self.processes.clone(),
            window,
            cx,
        )
        .map(|wipe| {
            let place = div().absolute().bottom_full();
            let place = match list_left {
                Some(x) => place.left(px(x)),
                None => place.left(space::SM),
            };
            deferred(place.child(wipe))
        });
        let strip_bounds = self.bounds.clone();
        let view = cx.entity().downgrade();
        let measure_strip = canvas(
            move |b, window, _| {
                let old = strip_bounds.borrow_mut().insert(STRIP.into(), b);
                if old.is_none_or(|o| o.size != b.size) {
                    window.on_next_frame(move |_, cx| {
                        let _ = view.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top(px(-1.0))
        .bottom_0()
        .left_0()
        .w_full();
        let (moved, released) = (cx.entity().downgrade(), cx.entity().downgrade());
        let follow_pointer = canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase.capture() {
                        let held = ev.pressed_button == Some(MouseButton::Left);
                        let _ = moved.update(cx, |t, cx| {
                            if held {
                                t.drag_resize(ev.position.y, cx);
                            } else {
                                t.end_resize(cx);
                            }
                        });
                    }
                });
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase.capture() && ev.button == MouseButton::Left {
                        let _ = released.update(cx, |t, cx| {
                            t.drag_resize(ev.position.y, cx);
                            t.end_resize(cx);
                        });
                    }
                });
            },
        )
        .absolute();
        let handle = div()
            .id(RESIZE)
            .debug_selector(|| RESIZE.into())
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h(px(HANDLE_HEIGHT))
            .occlude()
            .cursor(CursorStyle::ResizeUpDown)
            .tooltip(|window, cx| {
                gpui_component::tooltip::Tooltip::new("Drag to resize, double-click to reset")
                    .build(window, cx)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.start_resize(ev, cx);
                }),
            )
            .child(measure(&self.bounds, RESIZE.into()));
        #[allow(clippy::cast_precision_loss, reason = "a text size")]
        let text = px(size as f32);
        let stretch = settle("status-stretch", self.resize_over, window, cx);
        let strip = div()
            .id("ticker")
            .relative()
            .flex_none()
            .w_full()
            .h(px((strip_height(size) + stretch).max(0.0)))
            .flex()
            .items_center()
            .overflow_hidden()
            .text_size(text)
            .border_t_1()
            .border_color(theme.border)
            .text_color(theme.foreground)
            .child(paint_probe("ticker"))
            .child(measure_strip)
            .children((!left.is_empty()).then(|| {
                let places = cluster().relative().children(left);
                #[cfg(test)]
                let places = places.child(measure(&self.bounds, "places".into()));
                places
            }))
            .child(self.render_cards_button(card, size, cx))
            .child(div().flex_1().min_w_0())
            .children((!right.is_empty()).then(|| {
                cluster()
                    .relative()
                    .children(right)
                    .child(measure(&self.bounds, USAGE.into()))
            }))
            .child(handle)
            .child(follow_pointer);
        let strip = self.with_menu(strip, None, STRIP, cx);
        if let Some(settings) = self.area.read(cx).settings() {
            self.menu.update(cx, |menu, _| menu.sync(settings));
        }
        div()
            .relative()
            .w_full()
            .child(strip)
            .children(table)
            .children(log)
            .children(list)
            .child(self.menu.clone())
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards_panel::PANEL_WIDTH;
    use kiln_core::usage::UsageReport;

    /// At `assert_eq!(panel_left(250.0, 200.0, 300.0, …`: A strip narrower than the panel keeps the
    /// margin.
    #[test]
    fn the_panel_starts_under_its_chip_and_stays_inside_the_strip() {
        assert_eq!(panel_left(300.0, 200.0, 1000.0, PANEL_WIDTH), 100.0);
        assert_eq!(panel_left(200.0, 200.0, 1000.0, PANEL_WIDTH), PANEL_MARGIN);
        assert_eq!(
            panel_left(1100.0, 200.0, 1000.0, PANEL_WIDTH),
            1000.0 - PANEL_WIDTH - PANEL_MARGIN
        );
        assert_eq!(panel_left(250.0, 200.0, 300.0, PANEL_WIDTH), PANEL_MARGIN);
    }

    #[test]
    fn the_fresh_button_shrinks_before_anything_hides() {
        let widths = [(110, 100.0), (10, 100.0), (100, 120.0)];
        assert_eq!(
            fit_fresh(&widths, 60.0, 400.0),
            (false, vec![true, true, true])
        );
        assert_eq!(
            fit_fresh(&widths, 60.0, 300.0),
            (true, vec![true, true, true])
        );
        assert_eq!(
            fit_fresh(&widths, 60.0, 150.0),
            (true, vec![true, false, false])
        );
    }

    /// The three token counts are one segment with its two rules, so they fit or go together.
    #[test]
    fn the_token_counts_take_their_rules_and_go_together() {
        let report = UsageReport {
            total: kiln_core::usage::Periods {
                today: kiln_core::usage::Tokens {
                    input: 100,
                    output: 1200,
                    cache_read: 900,
                    cache_creation: 0,
                },
                ..Default::default()
            },
            ..UsageReport::default()
        };
        let segments = status_bar_model::segments(&report, None, OffsetDateTime::UNIX_EPOCH);
        let [tokens] = &segments[..] else {
            panic!("{segments:?}");
        };
        assert_eq!(rules_within(tokens), 2);
        let mut bare = tokens.clone();
        bare.key = SegmentKey::Models;
        let rules = 2.0 * (1.0 + space::XS.as_f32());
        assert_eq!(segment_width(tokens, 12), segment_width(&bare, 12) + rules);
        let item = [(tokens.key.priority(), segment_width(tokens, 12))];
        assert_eq!(fit(&item, segment_width(tokens, 12)), [true]);
        assert_eq!(fit(&item, segment_width(tokens, 12) - 1.0), [false]);
    }

    #[test]
    fn the_strip_and_meters_grow_with_the_text() {
        assert!((strip_height(11) - 29.333).abs() < 0.001);
        assert_eq!(strip_height(12), 32.0);
        assert_eq!(strip_height(15), 40.0);
        assert_eq!(strip_height(18), 48.0);
    }

    #[test]
    fn the_limit_bars_are_72_px_at_the_default_size() {
        assert_eq!([11, 12, 15, 18].map(meter_width), [66.0, 72.0, 90.0, 108.0]);
    }

    #[test]
    fn a_drag_snaps_to_whole_text_sizes_and_stops_at_the_limits() {
        let heights = [strip_height(10), strip_height(40), 38.0, 39.0];
        assert_eq!(heights.map(text_for_height), [11, 18, 14, 15]);
    }

    #[test]
    fn a_bigger_bar_drops_items_in_the_same_order() {
        let segment = |key, text: &str, meter| Segment {
            key,
            parts: vec![status_bar_model::Part {
                text: text.to_owned(),
                tooltip: None,
                model: None,
            }],
            meter,
            level: Level::Normal,
            reset: None,
            colour: None,
        };
        let segments = [
            segment(SegmentKey::FiveHour, "5h 93%", Some(93)),
            segment(SegmentKey::SevenDay, "7d 41%", Some(41)),
            segment(SegmentKey::Context, "context 78%", None),
            segment(SegmentKey::Cache, "cache 42m", None),
            segment(SegmentKey::CostToday, "$3.10 today", None),
            segment(SegmentKey::Lines, "+156 -23", None),
        ];
        let shown = |size| {
            let widths: Vec<(u8, f32)> = segments
                .iter()
                .map(|s| (s.key.priority(), segment_width(s, size)))
                .collect();
            segments
                .iter()
                .zip(fit(&widths, 420.0))
                .filter_map(|(s, shown)| shown.then_some(s.key))
                .collect::<Vec<_>>()
        };
        let (small, big) = (shown(11), shown(18));
        assert!(big.len() < small.len(), "{small:?} {big:?}");
        assert!(
            big.iter().all(|key| small.contains(key)),
            "{small:?} {big:?}"
        );
        assert!(small.contains(&SegmentKey::FiveHour));
        assert!(big.contains(&SegmentKey::FiveHour));
    }
}
