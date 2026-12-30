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
    Bounds, Context, Entity, IntoElement, Pixels, Render, SharedString, Window, div, prelude::*, px,
};
use gpui_component::{ActiveTheme, IconNamed};
use kiln_core::session::Binding;
use kiln_core::terminal::TerminalId;
use kiln_core::time::OffsetDateTime;
use kiln_core::windows::WindowId;

use crate::activity_feed::ActivityFeed;
use crate::cards_panel::CardsPanel;
use crate::checks_panel::ChecksPanel;
use crate::processes_panel::ProcessesPanel;
use crate::start_box::account_label;
use crate::status_bar_model::{self, Segment, fit};
use crate::terminal_area::TerminalArea;
use crate::terminal_header::Header;
use crate::ticker_model::{TickerItem, card_button};
use crate::tokens::space;
use crate::ui::{Pulses, paint_probe};
use crate::usage_panel::UsagePanel;

use activity::{activity_width, new_processes};
use checks::{check_widths, new_checks_panel};
use layout::{fit_fresh, panel_left, place_widths, places};
use resize::follow_pointer;
use usage::{fresh_width, new_usage_panel, segment_widths};

mod activity;
mod cards_button;
mod checks;
mod layout;
mod menu;
mod resize;
mod usage;

pub use layout::strip_height;
pub(crate) use layout::{bar_content, button_height, measure};
pub(crate) use usage::meter_bar;

/// How often the time until a limit resets is redrawn.
const COUNTDOWN_EVERY: Duration = Duration::from_secs(30);
/// The check button goes after the usage figures and before the Ticket buttons.
const CHECKS_PRIORITY: u8 = 150;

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
    cards_state: cards_button::State,
    pulses: Pulses,
    usage: Entity<UsagePanel>,
    usage_state: usage::State,
    checks: Entity<ChecksPanel>,
    processes: Entity<ProcessesPanel>,
    /// The activity log of this window, which the Activity button opens.
    feed: Entity<ActivityFeed>,
    check_state: checks::State,
    /// The account of the Session focused last, whose figures a shell or file leaves standing.
    account: RefCell<Option<String>>,
    resize: resize::State,
    menu: menu::State,
}

/// The key of the usage section in `bounds`.
const USAGE: &str = "usage";

/// The card button, which the panel grows out of.
const CARDS: &str = "cards";

/// The key of the strip itself in `bounds`.
const STRIP: &str = "strip";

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
        let usage = new_usage_panel(&area, window, &bounds, cx);
        let checks = new_checks_panel(&area, window, &bounds, cx);
        cx.observe(&feed, |_, _, cx| cx.notify()).detach();
        let processes = new_processes(&area, window, &bounds, win, cx);
        let menu = menu::State::new(cx);
        Self {
            menu,
            processes,
            feed,
            checks,
            check_state: checks::State::default(),
            account: RefCell::default(),
            resize: resize::State::default(),
            usage,
            usage_state: usage::State::new(),
            area,
            window,
            cards_panel,
            bounds,
            cards_state: cards_button::State::default(),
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

    #[cfg(test)]
    pub fn bar_menu(&self) -> Entity<crate::bar_menu::BarMenu> {
        self.menu.bar.clone()
    }

    /// Where a part of the bar was last painted.
    #[cfg(test)]
    pub fn painted(&self, key: &str) -> Option<Bounds<Pixels>> {
        self.bounds.borrow().get(key).copied()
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
        let Some(settings) = area.settings().filter(|s| !s.accounts.is_empty()) else {
            return status_bar_model::visible(segments, area.status_bar_hidden());
        };
        let (name, colour) = account_label(
            area.account_names(),
            &settings.first_account_colour,
            &settings.accounts,
            account.as_deref(),
        );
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

    /// The items the strip shows now.
    pub fn items(&self, cx: &gpui::App) -> Vec<TickerItem> {
        self.area.read(cx).ticker_items()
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.pulse_arrivals(cx);
        self.pulse_run_ends(cx);
        let card = card_button(&self.items(cx));
        let focused = self.focused(cx);
        let check = self.check_label(cx).zip(
            focused
                .as_ref()
                .and_then(|f| Some(f.session.as_ref()?.0.clone())),
        );
        let segments = self.segments(cx);
        let fresh = self.fresh_offered(focused.as_ref(), &segments, cx);
        let activity = self.activity_shown(focused.as_ref(), cx);
        let open = self.usage.read(cx).is_open();
        let log_open = self.checks.read(cx).is_open();
        let running = self.running_label(cx);
        let list_open = self.processes.read(cx).is_open();
        let theme = cx.theme().clone();
        let size = self.size(cx);
        let height = button_height(size).as_f32();

        let places = places(focused.as_ref(), running);
        let gap = space::SM.as_f32();
        let widths: Vec<(u8, f32)> = place_widths(&places, size, gap)
            .chain(segment_widths(&segments, size))
            .chain(activity_width(activity, height, gap))
            .chain(check_widths(check.as_ref(), size, gap))
            .chain(fresh_width(fresh.as_ref(), size, height, gap))
            .collect();
        let available = self.room(&segments, &card, size, height, gap);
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
        let fresh = self.fresh_element(fresh, fresh_shown, compact, size);

        let cluster = || {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(space::SM)
                .px(space::SM)
        };
        let (running, mut left) = self.place_buttons(places, place_shown, focused.as_ref(), size);
        let log_left = self.push_checks(&mut left, check, check_shown, size, cx);
        self.push_activity(&mut left, activity_shown, size, cx);
        let list_left = self.push_running(&mut left, running, size, cx);
        let shown = (segment_shown, reset_shown);
        let (right, left_of) = self.push_right(&segments, shown, fresh, &theme, size, cx);
        let table = self.usage_popup(open, left_of, window, cx);
        let log = self.checks_popup(log_open, log_left, window, cx);
        let list = self.running_popup(list_open, list_left, window, cx);
        let measure_strip = self.measure_strip(cx);
        let follow_pointer = follow_pointer(cx);
        let handle = self.resize_handle(cx);
        #[allow(clippy::cast_precision_loss, reason = "a text size")]
        let text = px(size as f32);
        let stretch = self.settled_stretch(window, cx);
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
        let strip = self.with_bar_menu(strip, cx);
        div()
            .relative()
            .w_full()
            .child(strip)
            .children(table)
            .children(log)
            .children(list)
            .child(self.menu.bar.clone())
            .into_any_element()
    }
}
