use std::collections::HashSet;

use gpui::{AnyElement, App, ClickEvent, Context, Div, SharedString, Window, div, prelude::*, px};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::scroll::ScrollableElement;
use gpui_component::{ActiveTheme, Selectable, Sizable, Theme};
use kiln_core::cards::Card;
use kiln_core::pr_card;
use kiln_core::terminal::TerminalId;
use kiln_core::time::OffsetDateTime;

use super::{CardCmd, CardUi, CardsPanel, LIST_HEIGHT, quiet, render_card};
use crate::cards_model::{CardFilter, PanelTarget, hold_order, is_put_aside, open_counts, visible};
use crate::motion::{pulse, staged};
use crate::tokens::{HIT_TARGET, radius, space, text};
use crate::usage_line::{Subject, usage_line};

#[derive(Default)]
pub(super) struct State {
    /// The Tickets whose usage line is grown into its counts.
    pub(super) usage_open: HashSet<String>,
}

impl CardsPanel {
    /// A compact row card for a waiting Session or Ticket.
    pub(super) fn render_row(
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
                        this.area.update(cx, |a, acx| a.open_ticket(&ticket, acx));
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

    pub(super) fn render_needs(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let rows = self.area.read(cx).needs_you();
        rows.into_iter()
            .map(|r| {
                let id = SharedString::from(format!("needs-row-{}", r.session));
                self.render_row(id, r.label, r.message, Some(r.terminal), None, cx)
            })
            .collect()
    }

    pub(super) fn render_tickets(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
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

    pub(super) fn render_body(
        &mut self,
        listed: &HashSet<String>,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match self.view {
            PanelTarget::Cards(_) => self.render_cards(listed, window, cx),
            PanelTarget::NeedsYou => {
                let mut rows = self.render_needs(cx);
                if rows.is_empty() {
                    rows.push(quiet("Nothing needs you.", theme));
                }
                scrolling(rows).into_any_element()
            }
            PanelTarget::Tickets => {
                let mut rows = self.render_tickets(cx);
                if rows.is_empty() {
                    rows.push(quiet("No Tickets await you.", theme));
                }
                scrolling(rows).into_any_element()
            }
            PanelTarget::Retro => self.retro.clone().into_any_element(),
            PanelTarget::Sessions => self.live.clone().into_any_element(),
            PanelTarget::Inbox => self.render_inbox(theme, cx),
        }
    }

    /// The Cards view: filters, the "show resolved" and "this ticket only" switches, the cards.
    pub(super) fn render_cards(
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
        let (shown, asked) = self.order_cards(&cards, open_ticket.as_deref(), window, cx);
        let (drawn, fold_at, aside_count, list_height) = self.lay_out(&shown, window);
        self.focus_listed(&shown, &drawn, asked.as_deref(), window, cx);
        self.disarm_unfocused(window, cx);
        self.watch_drawn(&drawn, cx);
        let (decisions, infos) = open_counts(&cards);
        let header = self.render_header(&cards, open_ticket.as_ref(), cx);
        let usage = self.render_ticket_usage(open_ticket.as_ref(), window, cx);
        let list = self.render_rows(
            &cards,
            &shown,
            drawn,
            fold_at,
            aside_count,
            now,
            listed,
            &theme,
            window,
            cx,
        );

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

    /// At `let reading = !self.focus_first`: The card being read never moves: new ones wait at the
    /// end.
    pub(super) fn order_cards<'a>(
        &mut self,
        cards: &'a [Card],
        open_ticket: Option<&str>,
        window: &Window,
        cx: &App,
    ) -> (Vec<&'a Card>, Option<String>) {
        let mut shown = visible(cards, &self.state, open_ticket);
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
        (shown, asked)
    }

    /// At `let (aside, mut drawn): (Vec<&Card>, Vec<&Card>)`: Put-aside cards wait under their
    /// fold, after the open ones.
    pub(super) fn lay_out<'a>(
        &self,
        shown: &[&'a Card],
        window: &Window,
    ) -> (Vec<&'a Card>, Option<usize>, usize, f32) {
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
        (drawn, fold_at, aside_count, list_height)
    }

    pub(super) fn focus_listed(
        &mut self,
        shown: &[&Card],
        drawn: &[&Card],
        asked: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for c in shown {
            self.card_focus
                .entry(c.id.clone())
                .or_insert_with(|| cx.focus_handle().tab_stop(true));
        }
        if let Some(id) = asked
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
    }

    pub(super) fn disarm_unfocused(&mut self, window: &Window, cx: &App) {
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
    }

    pub(super) fn watch_drawn(&mut self, drawn: &[&Card], cx: &mut Context<Self>) {
        let watched: Vec<String> = drawn
            .iter()
            .filter(|c| c.is_open() && pr_card::is_pr(c))
            .map(|c| c.id.clone())
            .collect();
        self.watch_checks(&watched, cx);
    }

    pub(super) fn render_header(
        &self,
        cards: &[Card],
        open_ticket: Option<&String>,
        cx: &mut Context<Self>,
    ) -> Div {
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
        if let Some(t) = open_ticket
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
        header
    }

    /// At `let usage = self.render_ticket_usage(..)` in `render_cards`: Under the header of a Ticket's cards: what its Sessions used.
    pub(super) fn render_ticket_usage(
        &self,
        open_ticket: Option<&String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        open_ticket
            .filter(|_| self.state.ticket_only)
            .and_then(|t| {
                let subject = Subject::Ticket(t.clone());
                let total = self.area.read(cx).usage_totals().get(&subject)?.clone();
                let key = t.clone();
                let grown = self.list.usage_open.contains(t);
                let toggle = cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if !this.list.usage_open.remove(&key) {
                        this.list.usage_open.insert(key.clone());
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
            })
    }

    /// At `for (rank, c) in (0_u32..).zip(&drawn)`: Decisions come first in `shown`, so the leading
    /// card is also staged first.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_rows(
        &mut self,
        cards: &[Card],
        shown: &[&Card],
        drawn: Vec<&Card>,
        fold_at: Option<usize>,
        aside_count: usize,
        now: OffsetDateTime,
        listed: &HashSet<String>,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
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
            let card = render_card(&view, ui, &focus, window, theme, cx, Self::on_card);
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
        list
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
