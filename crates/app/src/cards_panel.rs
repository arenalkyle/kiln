//! The card panel (19.1): the one panel that grows out of a status bar chip (or the Catch up
//! button). Its views are the chips' contents (Sessions that need you, cards, Tickets awaiting
//! you) and "Since you last looked". [`render_card`] is the reusable card component: Session and
//! Ticket with the age, the title, the answer (or the body from the core markdown block model,
//! condensed), a row per option of a Decision, the folded evidence, one button per option and
//! "Open". Keyboard: a card takes focus
//! (Tab), Enter picks its primary option, Esc closes an expansion and then the panel. A Script
//! card (11.2) draws the whole command, uncondensed and as plain text, and offers "Save Script"
//! only once it does.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, IntoElement, KeyBinding, Render,
    SharedString, StyledImage, Subscription, Window, actions, div, img, prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::scroll::ScrollableElement;
use gpui_component::{ActiveTheme, Selectable, Sizable, Theme};
use kiln_core::cards::{Card, CardKind};
use kiln_core::md::Doc;
use kiln_core::scripts::card::{self as script, Step};
use kiln_core::terminal::TerminalId;
use kiln_core::time::OffsetDateTime;
use kiln_core::windows::WindowId;

use crate::brief_panel::BriefPanel;
use crate::cards_model::{
    CardFilter, CardView, EvidenceView, OptionRow, PanelState, PanelTarget, ScriptView, card_view,
    hold_order, open_counts, visible, with_script, with_session,
};
use crate::markdown::{DocRender, render_doc};
use crate::motion::{busy_after, pulse, staged, wipe_in};
use crate::terminal_area::TerminalArea;
use crate::terminal_view::OpenPath;
use crate::tokens::{HIT_TARGET, QUIET_OPACITY, radius, space, text};
use crate::ui::Pulses;

actions!(kiln_cards, [CardPrimary, CardEscape, ClosePanel]);

/// Width of the panel; the status bar keeps it inside the window.
pub const PANEL_WIDTH: f32 = 460.0;

/// The inside of a card: the panel less its padding and border and the card's. An image needs
/// this as a definite width, or GPUI leaves its height at its pixels.
fn image_width() -> gpui::Pixels {
    px(PANEL_WIDTH) - (space::SM + space::LG) * 2.0 - px(4.0)
}

/// Key bindings that apply while the panel or a card in it has focus.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", CardPrimary, Some("KilnCard")),
        KeyBinding::new("escape", CardEscape, Some("KilnCard")),
        KeyBinding::new("escape", ClosePanel, Some("KilnPanel")),
    ]);
}

/// What a card's buttons and keys ask for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardCmd {
    /// Pick option `key` of card `id`.
    Option { id: String, key: String },
    /// Show the card's whole body, or condense it again.
    ToggleExpand(String),
    /// Fold the card's evidence out, or away.
    ToggleEvidence(String),
    /// Show a file of the evidence in a File tab, at its line.
    OpenFile { path: PathBuf, line: Option<u32> },
    /// Show the diff sidebar on the Session of card `id`.
    OpenDiff(String),
    /// Esc: close the expansion, else the panel.
    Escape(String),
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

fn kind_color(kind: CardKind, theme: &Theme) -> gpui::Hsla {
    match kind {
        CardKind::Decision => theme.primary,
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
        .gap(space::SM)
        .p(space::LG)
        .rounded(radius::LG)
        .border_1()
        // An open Decision wears the accent: it is the card that asks something.
        .border_color(
            if focused || (v.kind == CardKind::Decision && v.resolved.is_none()) {
                theme.primary
            } else {
                theme.border
            },
        )
        .bg(theme.popover)
        .when(v.resolved.is_some(), |d| d.opacity(QUIET_OPACITY));

    // Session and Ticket, age; then the title and the answer.
    let muted = theme.muted_foreground;
    let mut head = div()
        .flex()
        .items_center()
        .gap(space::SM)
        .text_size(text::CAPTION)
        .text_color(muted);
    if v.kind == CardKind::Info {
        head = head.child(
            div()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(accent)
                .child("Info"),
        );
    }
    head = match v.terminal {
        Some((_, terminal)) => head.child(
            Button::new(SharedString::from(format!("card-session-{}", v.id)))
                .xsmall()
                .h(HIT_TARGET)
                .ghost()
                .label(v.who.clone())
                .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                    on(this, CardCmd::Focus(terminal), w, cx);
                })),
        ),
        None => head.child(div().min_w_0().child(v.who.clone())),
    };
    if v.urgent {
        head = head.child(
            div()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme.foreground)
                .child("Urgent"),
        );
    }
    head = head
        .child(div().flex_1())
        .child(div().flex_none().child(v.age.clone()));
    card = card.child(head).child(
        div()
            .min_w_0()
            .text_size(text::TITLE)
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(v.title.clone()),
    );
    if let Some(answer) = &v.answer {
        card = card.child(div().text_size(text::BODY).child(answer.clone()));
    }

    // Body: the core markdown block model, condensed unless expanded.
    if !v.body.text.is_empty() {
        let mut body = markdown(&v.body.text, &format!("card-body-{}", v.id), theme);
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

    if !v.rows.is_empty() {
        let mut rows = div().flex().flex_col().gap(space::XS);
        for row in &v.rows {
            rows = rows.child(render_row(&v.id, row, theme));
        }
        card = card.child(rows);
    }
    if let Some(e) = &v.evidence {
        let toggle = Button::new(SharedString::from(format!("card-evidence-{}", v.id)))
            .xsmall()
            .h(HIT_TARGET)
            .ghost()
            .label(e.summary())
            .selected(v.unfolded)
            .on_click(cx.listener({
                let id = id.clone();
                move |this, _: &ClickEvent, w, cx| {
                    on(this, CardCmd::ToggleEvidence(id.clone()), w, cx);
                }
            }));
        card = card.child(div().flex().child(toggle));
        if v.unfolded {
            card = card.child(wipe_in(
                SharedString::from(format!("card-evidence-open-{}", v.id)),
                render_evidence(&v.id, e, v.terminal.is_some(), theme, cx, on),
            ));
        }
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
                .h(HIT_TARGET)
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
        // One primary action per card: the recommended one, which Enter also picks. A Script
        // card has no Enter, so its first button leads.
        let leads = match &v.primary {
            Some(key) => *key == o.key,
            None => n == 0 && o.key != script::DISMISS,
        };
        if v.kind == CardKind::Decision && leads {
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
                .h(HIT_TARGET)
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
                    .h(HIT_TARGET)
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
                    .h(HIT_TARGET)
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

fn markdown(text_md: &str, id: &str, theme: &Theme) -> gpui::Div {
    let doc = Doc::parse(text_md);
    let mut r = DocRender {
        theme,
        id,
        link_clicked: Rc::default(),
        on_action: None,
        on_link: None,
        editing: None,
    };
    div().text_size(text::SMALL).child(render_doc(&doc, &mut r))
}

/// An option as a row: a radio mark (nothing is chosen), the label and the "Recommended" tag,
/// then what it gives up and gets, then what it does. Agent text is drawn as plain text.
fn render_row(card: &str, row: &OptionRow, theme: &Theme) -> AnyElement {
    let muted = theme.muted_foreground;
    let mut top = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(space::SM)
        .child(
            div()
                .min_w_0()
                .text_size(text::BODY)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(row.label.clone()),
        );
    if row.recommended {
        top = top.child(
            div()
                .flex_none()
                .px(space::XS)
                .rounded(radius::SM)
                .border_1()
                .border_color(theme.primary)
                .text_size(text::CAPTION)
                .text_color(theme.primary)
                .child("Recommended"),
        );
    }
    let mut lines = div().flex_1().min_w_0().flex().flex_col().child(top);
    if row.gives.is_some() || row.gets.is_some() {
        let mut trade = div()
            .flex()
            .flex_wrap()
            .gap_x(space::LG)
            .text_size(text::SMALL);
        if let Some(gives) = &row.gives {
            trade = trade.child(div().min_w_0().child(format!("Gives up {gives}")));
        }
        if let Some(gets) = &row.gets {
            trade = trade.child(div().min_w_0().child(format!("Gets {gets}")));
        }
        lines = lines.child(trade);
    }
    if let Some(effect) = &row.effect {
        lines = lines.child(
            div()
                .text_size(text::CAPTION)
                .text_color(muted)
                .child(effect.clone()),
        );
    }
    div()
        .id(SharedString::from(format!("card-row-{card}-{}", row.key)))
        .flex()
        .gap(space::SM)
        .p(space::SM)
        .rounded(radius::SM)
        .border_1()
        .border_color(theme.border)
        .child(
            div()
                .flex_none()
                .mt(px(3.0))
                .size(px(12.0))
                .rounded_full()
                .border_1()
                .border_color(muted),
        )
        .child(lines)
        .into_any_element()
}

/// The last two parts of `path`, with its line.
fn short_file(path: &str, line: Option<u32>) -> String {
    let mut parts: Vec<&str> = path.rsplit(['/', '\\']).take(2).collect();
    parts.reverse();
    let name = parts.join("/");
    line.map_or(name.clone(), |l| format!("{name}:{l}"))
}

/// The folded part, in place: the detail, a button per file, the diff and the image.
fn render_evidence<V: 'static>(
    card: &str,
    e: &EvidenceView,
    session_open: bool,
    theme: &Theme,
    cx: &mut Context<V>,
    on: CardHandler<V>,
) -> gpui::Div {
    let mut out = div().flex().flex_col().gap(space::SM).w_full().min_w_0();
    if !e.detail.is_empty() {
        out = out.child(markdown(&e.detail, &format!("card-detail-{card}"), theme));
    }
    let mut links = div().flex().flex_wrap().items_center().gap(space::XS);
    for (n, file) in e.files.iter().enumerate() {
        let (path, line) = (PathBuf::from(&file.path), file.line);
        links = links.child(
            Button::new(SharedString::from(format!("card-file-{card}-{n}")))
                .xsmall()
                .h(HIT_TARGET)
                .label(short_file(&file.path, file.line))
                .tooltip(file.path.clone())
                .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                    let path = path.clone();
                    on(this, CardCmd::OpenFile { path, line }, w, cx);
                })),
        );
    }
    // The sidebar would show other work than this card's once its Session is gone.
    if e.diff && !session_open {
        links = links.child(
            div()
                .text_size(text::CAPTION)
                .text_color(theme.muted_foreground)
                .child("Diff: the Session is not open"),
        );
    } else if e.diff {
        let id = card.to_owned();
        links = links.child(
            Button::new(SharedString::from(format!("card-diff-{card}")))
                .xsmall()
                .h(HIT_TARGET)
                .label("Show diff")
                .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                    on(this, CardCmd::OpenDiff(id.clone()), w, cx);
                })),
        );
    }
    out = out.child(links);
    if let Some(image) = &e.image {
        let muted = theme.muted_foreground;
        out = out.child(
            img(PathBuf::from(image))
                .w(image_width())
                .max_w_full()
                .with_fallback(move || {
                    div()
                        .text_size(text::CAPTION)
                        .text_color(muted)
                        .child("Image not available")
                        .into_any_element()
                }),
        );
    }
    out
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

/// The panel: a tab per view that has something, then the view.
pub struct CardsPanel {
    area: Entity<TerminalArea>,
    window: WindowId,
    brief: Entity<BriefPanel>,
    view: PanelTarget,
    /// The chip the panel grew from; `None` when the Catch up button opened it.
    origin: Option<&'static str>,
    state: PanelState,
    /// The card order on screen, kept while a card has the focus.
    shown: Vec<String>,
    card_focus: HashMap<String, FocusHandle>,
    focus: FocusHandle,
    /// What had focus before the panel opened; Esc gives it back.
    prior: Option<FocusHandle>,
    /// Take the keyboard at the next render (the panel just opened).
    focus_first: bool,
    was_open: bool,
    pulses: Pulses,
    /// The text of Script cards, read off the UI thread.
    scripts: HashMap<String, Result<Vec<Step>, String>>,
    reading: HashSet<String>,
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
            cx.notify();
        });
        let brief = cx.new(|_| BriefPanel::new(area.clone()));
        Self {
            area,
            window,
            brief,
            view: PanelTarget::Cards(CardFilter::All),
            origin: None,
            state: PanelState::default(),
            shown: Vec::new(),
            card_focus: HashMap::new(),
            focus: cx.focus_handle(),
            prior: None,
            focus_first: false,
            was_open: false,
            pulses: Pulses::default(),
            scripts: HashMap::new(),
            reading: HashSet::new(),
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

    /// A click on the element that opens `target`: opens it, or collapses it back.
    pub fn toggle(
        &mut self,
        target: PanelTarget,
        origin: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_open(cx) && self.view == target && self.origin == origin {
            self.dismiss(window, cx);
        } else {
            self.show(target, origin, cx);
        }
    }

    fn switch(&mut self, target: PanelTarget, cx: &mut Context<Self>) {
        // The facts are read each time the view comes up, not while it stays.
        if target == PanelTarget::CatchUp && !self.showing(target, cx) {
            self.brief.update(cx, BriefPanel::refresh);
        }
        if let PanelTarget::Cards(filter) = target {
            self.state.filter = filter;
            self.shown.clear();
        }
        self.view = target;
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.area.update(cx, |a, acx| a.set_cards_open(false, acx));
    }

    /// Closes on the user's own request: the keyboard goes back where it was.
    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(prior) = self.prior.take() {
            window.focus(&prior, cx);
        }
        self.close(cx);
    }

    // ---- view model (smoke and tests) ----

    /// The card views the panel draws in its Cards view, in order.
    pub fn views(&self, cx: &App) -> Vec<CardView> {
        let a = self.area.read(cx);
        let now = OffsetDateTime::now_utc();
        visible(a.cards(), &self.state, a.detail_ticket())
            .iter()
            .map(|c| self.view_of(c, a, now))
            .collect()
    }

    fn view_of(&self, c: &Card, a: &TerminalArea, now: OffsetDateTime) -> CardView {
        let mut v = card_view(c, self.state.expanded.contains(&c.id), now);
        v.delivery = a.delivery_view(&c.id);
        let open = c
            .session
            .as_ref()
            .and_then(|s| a.session_terminal(s.as_str()));
        v.unfolded = self.state.unfolded.contains(&c.id);
        with_script(with_session(v, c, open), c, self.scripts.get(&c.id))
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
                let resolved = self
                    .area
                    .update(cx, |a, acx| a.resolve_card_option(&id, &key, acx));
                cx.spawn(async move |this, cx| {
                    if resolved.recv_async().await == Ok(true) {
                        let _ = this.update(cx, |this, cx| {
                            // The card usually leaves the list, so the open count confirms it.
                            this.pulses.fire("counts");
                            cx.notify();
                        });
                    }
                })
                .detach();
            }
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
                if !self.state.collapse(&id) {
                    self.close(cx);
                }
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

    fn on_card(&mut self, cmd: CardCmd, window: &mut Window, cx: &mut Context<Self>) {
        let escape = matches!(cmd, CardCmd::Escape(_));
        self.handle(cmd, cx);
        if escape
            && !self.is_open(cx)
            && let Some(prior) = self.prior.take()
        {
            window.focus(&prior, cx);
        }
    }

    /// One tab per view with something in it, and always the one shown.
    fn render_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let (needs, cards, tickets) = {
            let a = self.area.read(cx);
            (
                !a.needs_you().is_empty(),
                !a.cards().is_empty(),
                !a.tickets_awaiting().is_empty(),
            )
        };
        let tabs = [
            ("Needs you", PanelTarget::NeedsYou, needs),
            ("Cards", PanelTarget::Cards(CardFilter::All), cards),
            ("Tickets", PanelTarget::Tickets, tickets),
            ("Since you last looked", PanelTarget::CatchUp, true),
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
    fn render_cards(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let (cards, open_ticket) = {
            let a = self.area.read(cx);
            let ticket = a.detail_ticket().filter(|_| a.tickets_enabled());
            (a.cards().to_vec(), ticket.map(str::to_owned))
        };
        let now = OffsetDateTime::now_utc();
        let mut shown = visible(&cards, &self.state, open_ticket.as_deref());
        // The card being read never moves: new ones wait at the end.
        let reading = !self.focus_first
            && self
                .card_focus
                .values()
                .any(|f| f.contains_focused(window, cx));
        if reading {
            shown = hold_order(shown, &self.shown);
        }
        self.shown = shown.iter().map(|c| c.id.clone()).collect();
        for c in &shown {
            self.card_focus
                .entry(c.id.clone())
                .or_insert_with(|| cx.focus_handle().tab_stop(true));
        }
        if self.focus_first
            && let Some(first) = shown.first().and_then(|c| self.card_focus.get(&c.id))
        {
            self.focus_first = false;
            self.prior = window.focused(cx);
            window.focus(first, cx);
        }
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

        let mut list = Vec::new();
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
        // Decisions come first in `shown`, so the leading card is also staged first.
        for (rank, c) in (0_u32..).zip(&shown) {
            self.read_script(c, cx);
            let view = self.view_of(c, self.area.read(cx), now);
            let focus = self
                .card_focus
                .get(&c.id)
                .cloned()
                .unwrap_or_else(|| cx.focus_handle());
            let card = render_card(&view, &focus, window, &theme, cx, Self::on_card);
            list.push(
                staged(
                    div().flex_none().child(card),
                    SharedString::from(format!("card-stage-{}", c.id)),
                    rank.min(4),
                )
                .into_any_element(),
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
            .child(scrolling(list))
            .into_any_element()
    }
}

/// A list that scrolls (and bounces) once it is taller than the panel allows.
fn scrolling(children: Vec<AnyElement>) -> impl IntoElement {
    div()
        .id("cards-scroll")
        .flex()
        .flex_col()
        .gap(space::SM)
        .max_h(px(440.0))
        .children(children)
        .overflow_y_scrollbar()
        .scroll_bounce(true)
}

impl Render for CardsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let tabs = self.render_tabs(cx);
        let body = match self.view {
            PanelTarget::Cards(_) => self.render_cards(window, cx),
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
            PanelTarget::CatchUp => self.brief.clone().into_any_element(),
        };
        // No card took the keyboard: the panel does, so that Esc closes it.
        if std::mem::take(&mut self.focus_first) {
            self.prior = window.focused(cx);
            window.focus(&self.focus, cx);
        }

        div()
            .id("cards-panel")
            .key_context("KilnPanel")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &ClosePanel, window, cx| this.dismiss(window, cx)))
            .occlude()
            .flex()
            .flex_col()
            .gap(space::SM)
            .p(space::SM)
            .w(px(PANEL_WIDTH))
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

fn quiet(message: &'static str, theme: &Theme) -> AnyElement {
    div()
        .text_size(text::BODY)
        .text_color(theme.muted_foreground)
        .child(message)
        .into_any_element()
}
