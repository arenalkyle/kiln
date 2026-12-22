//! The cards panel (8.1): a popover under the toolbar badge with the Workspace's cards, newest
//! first, Decisions before Info. [`render_card`] is the reusable card component (the 8.2 Ticker
//! draws the same [`CardView`]s): kind marker, title, source, body from the core markdown block
//! model (condensed, "Show full" expands in place), one button per option and "Open". Keyboard:
//! a card takes focus (Tab), Enter picks its primary option, Esc closes an expansion and then
//! the popover. A Script card (11.2) draws the whole command, uncondensed and as plain text, and
//! offers "Save Script" only once it does.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, IntoElement, KeyBinding, Render,
    SharedString, Subscription, Window, actions, div, prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::scroll::ScrollableElement;
use gpui_component::{ActiveTheme, Selectable, Sizable, Theme};
use kiln_core::cards::{Card, CardKind};
use kiln_core::md::Doc;
use kiln_core::scripts::card::{self as script, Step};
use kiln_core::time::OffsetDateTime;

use crate::cards_model::{
    CardFilter, CardView, PanelState, ScriptView, card_view, open_counts, visible, with_script,
};
use crate::markdown::{DocRender, render_doc};
use crate::motion::{pulse, staged, wipe_in};
use crate::terminal_area::TerminalArea;
use crate::tokens::{HIT_TARGET, QUIET_OPACITY, radius, space, text};
use crate::ui::Pulses;

actions!(kiln_cards, [CardPrimary, CardEscape]);

/// Key bindings that apply while a card has focus.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", CardPrimary, Some("KilnCard")),
        KeyBinding::new("escape", CardEscape, Some("KilnCard")),
    ]);
}

/// What a card's buttons and keys ask for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardCmd {
    /// Pick option `key` of card `id`.
    Option { id: String, key: String },
    /// Show the card's whole body, or condense it again.
    ToggleExpand(String),
    /// Esc: close the expansion, else the panel.
    Escape(String),
    /// Jump to the card's Session tab or Ticket.
    Open(String),
    /// Send an accepted finding now, without waiting for an idle agent.
    SendNow(String),
    /// Give up on sending an accepted finding.
    CancelDelivery(String),
}

/// Handler type of [`render_card`]: one entry point for everything a card can ask for.
pub type CardHandler<V> = fn(&mut V, CardCmd, &mut Window, &mut Context<V>);

fn kind_color(kind: CardKind, theme: &Theme) -> gpui::Hsla {
    match kind {
        CardKind::Decision => theme.warning,
        CardKind::Info => theme.muted_foreground,
    }
}

/// The card component: compact, focusable, with its options as buttons.
pub fn render_card<V: 'static>(
    v: &CardView,
    focus: &FocusHandle,
    window: &Window,
    theme: &Theme,
    cx: &mut Context<V>,
    on: CardHandler<V>,
) -> AnyElement {
    let focused = focus.is_focused(window);
    let accent = kind_color(v.kind, theme);
    let marker = match v.kind {
        CardKind::Decision => "Decision",
        CardKind::Info => "Info",
    };
    let id = v.id.clone();
    let mut card = div()
        .id(SharedString::from(format!("card-{}", v.id)))
        .key_context("KilnCard")
        .track_focus(focus)
        .on_action(cx.listener({
            let (id, primary) = (id.clone(), v.primary.clone());
            move |this, _: &CardPrimary, w, cx| {
                if let Some(key) = &primary {
                    on(
                        this,
                        CardCmd::Option {
                            id: id.clone(),
                            key: key.clone(),
                        },
                        w,
                        cx,
                    );
                }
            }
        }))
        .on_action(cx.listener({
            let id = id.clone();
            move |this, _: &CardEscape, w, cx| on(this, CardCmd::Escape(id.clone()), w, cx)
        }))
        .flex()
        .flex_none()
        .flex_col()
        .gap(space::XS)
        .p(space::MD)
        .rounded(radius::LG)
        .border_1()
        .border_color(if focused { theme.primary } else { theme.border })
        .bg(theme.popover)
        .when(v.resolved.is_some(), |d| d.opacity(QUIET_OPACITY));

    // Marker, title.
    card = card.child(
        div()
            .flex()
            .items_start()
            .gap(space::SM)
            .child(
                div()
                    .flex_none()
                    .px(space::XS)
                    .rounded(radius::SM)
                    .text_size(text::CAPTION)
                    .text_color(accent)
                    .border_1()
                    .border_color(accent)
                    .child(marker),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(text::BODY)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(v.title.clone()),
            ),
    );
    card = card.child(
        div()
            .text_size(text::CAPTION)
            .text_color(theme.muted_foreground)
            .child(v.source.clone()),
    );

    // Body: the core markdown block model, condensed unless expanded.
    if !v.body.text.is_empty() {
        let doc = Doc::parse(&v.body.text);
        let mut r = DocRender {
            theme,
            id: &format!("card-body-{}", v.id),
            link_clicked: Rc::default(),
            on_action: None,
            on_link: None,
            editing: None,
        };
        let mut body = div().text_size(text::SMALL).child(render_doc(&doc, &mut r));
        if v.body.truncated {
            body = body.child(div().text_color(theme.muted_foreground).child("\u{2026}"));
        }
        // The full body is uncovered in place.
        card = if v.expanded {
            card.child(wipe_in(
                SharedString::from(format!("card-full-{}", v.id)),
                body,
            ))
        } else {
            card.child(body)
        };
    }
    if let Some(s) = &v.script {
        card = card.child(render_script(s, theme));
    }
    if let Some(f) = &v.facts {
        card = card.child(
            div()
                .text_size(text::CAPTION)
                .text_color(theme.muted_foreground)
                .child(f.clone()),
        );
    }

    if let Some(d) = &v.delivery {
        card = card.child(
            div()
                .id(SharedString::from(format!("card-delivery-{}", v.id)))
                .text_size(text::CAPTION)
                .text_color(if d.sent { theme.success } else { theme.warning })
                .child(d.label.clone()),
        );
    }

    // Buttons.
    let mut row = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(space::XS)
        .pt(space::XS);
    if v.expandable {
        row = row.child(
            Button::new(SharedString::from(format!("card-expand-{}", v.id)))
                .xsmall()
                .ghost()
                .label(if v.expanded { "Show less" } else { "Show full" })
                .on_click(cx.listener({
                    let id = id.clone();
                    move |this, _: &ClickEvent, w, cx| {
                        on(this, CardCmd::ToggleExpand(id.clone()), w, cx);
                    }
                })),
        );
    }
    for (n, o) in v.options.iter().enumerate() {
        let (id, key) = (id.clone(), o.key.clone());
        let mut b = Button::new(SharedString::from(format!("card-{}-{}", v.id, o.key)))
            .small()
            .h(HIT_TARGET)
            .label(o.label.clone());
        // One primary action per card.
        if v.kind == CardKind::Decision && n == 0 && o.key != script::DISMISS {
            b = b.primary();
        } else {
            b = b.ghost();
        }
        if o.key == "dismiss" && n > 0 {
            b = b.ml(space::DESTRUCTIVE);
        }
        row = row.child(b.on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
            on(
                this,
                CardCmd::Option {
                    id: id.clone(),
                    key: key.clone(),
                },
                w,
                cx,
            );
        })));
    }
    if v.can_open {
        row = row.child(
            Button::new(SharedString::from(format!("card-open-{}", v.id)))
                .xsmall()
                .ghost()
                .label("Open")
                .on_click(cx.listener({
                    let id = id.clone();
                    move |this, _: &ClickEvent, w, cx| on(this, CardCmd::Open(id.clone()), w, cx)
                })),
        );
    }
    if let Some(d) = &v.delivery {
        if d.can_send_now {
            row = row.child(
                Button::new(SharedString::from(format!("card-send-{}", v.id)))
                    .xsmall()
                    .label(d.send_label)
                    .on_click(cx.listener({
                        let id = id.clone();
                        move |this, _: &ClickEvent, w, cx| {
                            on(this, CardCmd::SendNow(id.clone()), w, cx)
                        }
                    })),
            );
        }
        if d.can_cancel {
            row = row.child(
                Button::new(SharedString::from(format!("card-cancel-send-{}", v.id)))
                    .xsmall()
                    .ghost()
                    .ml(space::DESTRUCTIVE)
                    .label("Cancel send")
                    .on_click(cx.listener({
                        let id = id.clone();
                        move |this, _: &ClickEvent, w, cx| {
                            on(this, CardCmd::CancelDelivery(id.clone()), w, cx)
                        }
                    })),
            );
        }
    }
    if let Some(done) = &v.resolved {
        row = row.child(
            div()
                .text_size(text::CAPTION)
                .text_color(theme.muted_foreground)
                .child(format!("Resolved: {done}")),
        );
    }
    card.child(row).into_any_element()
}

/// Every line of the command, as plain text that wraps: no markdown, no line limit, no
/// ellipsis. What is drawn here is what "Save Script" writes.
fn render_script(script: &ScriptView, theme: &Theme) -> AnyElement {
    let note = |text: String, color| {
        div()
            .text_size(text::CAPTION)
            .text_color(color)
            .child(text)
            .into_any_element()
    };
    match script {
        ScriptView::Loading => note("Reading the command\u{2026}".into(), theme.muted_foreground),
        ScriptView::Unavailable(e) => note(format!("Cannot show it: {e}"), theme.warning),
        ScriptView::Ready(steps) => {
            let mut list = div().flex().flex_col().gap(space::XS).w_full().min_w_0();
            for (n, step) in steps.iter().enumerate() {
                list = list
                    .child(note(
                        format!("Step {} of {} \u{b7} {}", n + 1, steps.len(), step.tool),
                        theme.muted_foreground,
                    ))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .p(space::SM)
                            .rounded(radius::SM)
                            .bg(theme.muted)
                            .font_family(theme.mono_font_family.clone())
                            .text_size(text::SMALL)
                            .child(step.text.replace('\t', "    ")),
                    );
            }
            list.into_any_element()
        }
    }
}

/// The popover: filters, the "show resolved" and "this ticket only" switches, and the cards.
pub struct CardsPanel {
    area: Entity<TerminalArea>,
    state: PanelState,
    card_focus: HashMap<String, FocusHandle>,
    /// Focus the first card at the next render (the popover just opened).
    focus_first: bool,
    was_open: bool,
    pulses: Pulses,
    /// The text of Script cards, read off the UI thread.
    scripts: HashMap<String, Result<Vec<Step>, String>>,
    reading: HashSet<String>,
    _sub: Subscription,
}

impl CardsPanel {
    pub fn new(area: Entity<TerminalArea>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&area, |this, area, cx| {
            let open = area.read(cx).cards_open();
            if open && !this.was_open {
                this.focus_first = true;
            }
            this.was_open = open;
            cx.notify();
        });
        Self {
            area,
            state: PanelState::default(),
            card_focus: HashMap::new(),
            focus_first: false,
            was_open: false,
            pulses: Pulses::default(),
            scripts: HashMap::new(),
            reading: HashSet::new(),
            _sub: sub,
        }
    }

    // ---- view model (smoke and tests) ----

    /// The views the panel draws now, in order.
    pub fn views(&self, cx: &App) -> Vec<CardView> {
        let a = self.area.read(cx);
        let now = OffsetDateTime::now_utc();
        visible(a.cards(), &self.state, a.detail_ticket())
            .iter()
            .map(|c| {
                let mut v = card_view(c, self.state.expanded.contains(&c.id), now);
                v.delivery = a.delivery_view(&c.id);
                with_script(v, c, self.scripts.get(&c.id))
            })
            .collect()
    }

    pub fn set_filter(&mut self, filter: CardFilter, cx: &mut Context<Self>) {
        self.state.filter = filter;
        cx.notify();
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
    pub fn handle(&mut self, cmd: CardCmd, cx: &mut Context<Self>) {
        match cmd {
            CardCmd::Option { id, key } => {
                if key == script::SAVE {
                    // Read again next time, so a refused save shows what is there now.
                    let shown = matches!(self.scripts.remove(&id), Some(Ok(_)));
                    if !shown {
                        return;
                    }
                }
                let resolved = self.area.update(cx, |a, acx| {
                    a.resolve_card_option(&id, &key, acx);
                    a.cards().iter().any(|c| c.id == id && c.resolved.is_some())
                });
                if resolved {
                    // The card usually leaves the list, so the open count confirms it.
                    self.pulses.fire("counts");
                }
            }
            CardCmd::SendNow(id) => self.area.update(cx, |a, acx| a.send_delivery_now(&id, acx)),
            CardCmd::CancelDelivery(id) => {
                self.area.update(cx, |a, acx| a.cancel_delivery(&id, acx));
            }
            CardCmd::ToggleExpand(id) => self.state.toggle_expanded(&id),
            CardCmd::Escape(id) => {
                if !self.state.collapse(&id) {
                    self.area.update(cx, |a, acx| a.set_cards_open(false, acx));
                }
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

    /// Starts reading the text of an open Script card that is not here yet.
    fn read_script(&mut self, card: &Card, cx: &mut Context<Self>) {
        if !card.is_open()
            || !script::is_script(card)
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

    fn on_card(&mut self, cmd: CardCmd, _: &mut Window, cx: &mut Context<Self>) {
        self.handle(cmd, cx);
    }
}

impl Render for CardsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (cards, open_ticket) = {
            let a = self.area.read(cx);
            (a.cards().to_vec(), a.detail_ticket().map(str::to_owned))
        };
        let now = OffsetDateTime::now_utc();
        let shown = visible(&cards, &self.state, open_ticket.as_deref());
        for c in &shown {
            self.card_focus
                .entry(c.id.clone())
                .or_insert_with(|| cx.focus_handle().tab_stop(true));
        }
        if std::mem::take(&mut self.focus_first)
            && let Some(first) = shown.first().and_then(|c| self.card_focus.get(&c.id))
        {
            window.focus(first, cx);
        }
        let (decisions, infos) = open_counts(&cards);

        let mut filters = div().flex().items_center().gap(space::XS);
        for f in CardFilter::ALL {
            filters = filters.child(
                Button::new(SharedString::from(format!("cards-filter-{}", f.label())))
                    .small()
                    .ghost()
                    .label(f.label())
                    .selected(self.state.filter == f)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_filter(f, cx);
                    })),
            );
        }
        let mut header = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(space::SM)
            .child(filters)
            .child(
                Checkbox::new("cards-show-resolved")
                    .label("Show resolved")
                    .checked(self.state.show_resolved)
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        this.set_show_resolved(*on, cx);
                    })),
            );
        if let Some(t) = &open_ticket {
            header = header.child(
                Checkbox::new("cards-ticket-only")
                    .label(format!("Only {t}"))
                    .checked(self.state.ticket_only)
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        this.set_ticket_only(*on, cx);
                    })),
            );
        }

        let mut list = div()
            .id("cards-scroll")
            .flex()
            .flex_col()
            .gap(space::SM)
            .max_h(px(440.0));
        if shown.is_empty() {
            list = list.child(
                div()
                    .text_size(text::BODY)
                    .text_color(theme.muted_foreground)
                    .child(if cards.is_empty() {
                        "No cards yet."
                    } else {
                        "No cards match."
                    }),
            );
        }
        // Decisions come first in `shown`, so the leading card is also staged first.
        for (rank, c) in (0_u32..).zip(&shown) {
            let mut view = card_view(c, self.state.expanded.contains(&c.id), now);
            view.delivery = self.area.read(cx).delivery_view(&c.id);
            self.read_script(c, cx);
            let view = with_script(view, c, self.scripts.get(&c.id));
            let focus = self
                .card_focus
                .get(&c.id)
                .cloned()
                .unwrap_or_else(|| cx.focus_handle());
            let card = render_card(&view, &focus, window, &theme, cx, Self::on_card);
            list = list.child(staged(
                div().flex_none().child(card),
                SharedString::from(format!("card-stage-{}", c.id)),
                rank.min(4),
            ));
        }

        div()
            .id("cards-panel")
            .occlude()
            .flex()
            .flex_col()
            .gap(space::SM)
            .p(space::SM)
            .w(px(440.0))
            .rounded(radius::LG)
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .shadow_lg()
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
            .child(list.overflow_y_scrollbar().scroll_bounce(true))
            .child(crate::ui::paint_probe("cards-panel"))
    }
}
