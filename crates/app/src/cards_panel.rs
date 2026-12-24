//! The card panel (19.1): the one panel that grows out of a status bar chip (or the Catch up
//! button). Its views are the chips' contents (Sessions that need you, cards, Tickets awaiting
//! you) and "Since you last looked". [`render_card`] is the reusable card component: Session and
//! Ticket with the age, the title, the answer (or the body from the core markdown block model,
//! condensed), a row per option of a Decision, the folded evidence, one button per option and
//! "Open". A Decision is answered in place: choose a row, add a note, send; or something else,
//! later, decline. Put-aside cards wait under a fold. Keyboard: a card takes focus (Tab), 1 to 3
//! choose, Enter sends (an Info card: picks its primary option), L puts aside, Esc closes an
//! expansion and then the panel; in the text box Ctrl+Enter (Cmd+Enter) sends. A Script
//! card (11.2) draws the whole command, uncondensed and as plain text, and offers "Save Script"
//! only once it does.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use crate::image_view::{MarkdownImage, card_image};
use crate::usage_line::{Subject, usage_line};
use gpui::{
    Action, AnyElement, App, ClickEvent, Context, Entity, FocusHandle, IntoElement, KeyBinding,
    Pixels, Point, Render, SharedString, Subscription, Window, actions, div, prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Escape as InputEscape, Input, InputEvent, InputState};
use gpui_component::scroll::ScrollableElement;
use gpui_component::{ActiveTheme, Disableable, Selectable, Sizable, Theme};
use kiln_core::cards::{Card, CardKind, DECISION_META, DECLINE, OTHER};
use kiln_core::decide::REPLACED;
use kiln_core::md::Doc;
use kiln_core::scripts::card::{self as script, Step};
use kiln_core::terminal::TerminalId;
use kiln_core::time::OffsetDateTime;
use kiln_core::windows::WindowId;

use crate::brief_panel::BriefPanel;
use crate::cards_model::{
    CardFilter, CardView, EvidenceView, OptionRow, PanelState, PanelTarget, ScriptView, card_view,
    hold_order, is_put_aside, open_counts, outgoing, visible, with_script, with_session,
};
use crate::live_card::LivePanel;
use crate::markdown::{DocRender, render_doc};
use crate::motion::{busy_after, pulse, staged, wipe_in};
use crate::terminal_area::TerminalArea;
use crate::terminal_view::OpenPath;
use crate::tokens::{HIT_TARGET, radius, space, text};
use crate::ui::Pulses;

actions!(kiln_cards, [CardPrimary, CardLater, CardEscape, ClosePanel]);

/// A number key on a card: the row to choose, from 0.
#[derive(Clone, PartialEq, Eq, Action)]
#[action(namespace = kiln_cards, no_json)]
struct CardChoose(usize);

/// Width of the panel; the status bar keeps it inside the window.
pub const PANEL_WIDTH: f32 = 460.0;

/// The inside of a card: the panel less its padding and border and the card's. An image needs
/// this as a definite width, or GPUI leaves its height at its pixels.
pub(crate) fn image_width() -> gpui::Pixels {
    px(PANEL_WIDTH) - (space::SM + space::LG) * 2.0 - px(4.0)
}

/// Key bindings that apply while the panel or a card in it has focus. `KilnCardKeys` is on a
/// card only while it has the focus itself, so these never take a key from its text box or from
/// a button in it.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", CardPrimary, Some("KilnCardKeys")),
        KeyBinding::new("1", CardChoose(0), Some("KilnCardKeys")),
        KeyBinding::new("2", CardChoose(1), Some("KilnCardKeys")),
        KeyBinding::new("3", CardChoose(2), Some("KilnCardKeys")),
        KeyBinding::new("l", CardLater, Some("KilnCardKeys")),
        KeyBinding::new("escape", CardEscape, Some("KilnCard")),
        KeyBinding::new("escape", ClosePanel, Some("KilnPanel")),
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

fn kind_color(kind: CardKind, theme: &Theme) -> gpui::Hsla {
    match kind {
        CardKind::Decision => theme.primary,
        CardKind::Info => theme.muted_foreground,
    }
}

/// What a card draws besides its view.
pub struct CardUi<'a> {
    /// The text box of an agent's card.
    pub note: Option<&'a Entity<InputState>>,
    /// See [`Pulses::count`].
    pub pulse: u64,
}

/// The card component: compact, focusable, with its options as buttons.
///
/// At `.border_color`: An open Decision wears the accent: it is the card that asks something.
///
/// At `.when(v.resolved.is_some(), |d| …`: A resolved card steps back by colour: fading it whole
/// would cost its contrast.
///
/// At `if !v.body.text.is_empty()`: Body: the core markdown block model, condensed unless expanded.
///
/// At `card = if v.expanded`: The full body is uncovered in place.
///
/// At `if matches!(event, ClickEvent::Mouse(_))`: After a click Enter sends; a keyboard user stays
/// on the row.
///
/// At `let leads = match &v.primary`: One primary action per card: the recommended one, which Enter
/// also picks. A Script card has no Enter, so its first button leads.
pub fn render_card<V: 'static>(
    v: &CardView,
    ui: CardUi<'_>,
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
        .key_context(if focused {
            "KilnCard KilnCardKeys"
        } else {
            "KilnCard"
        })
        .track_focus(focus)
        .relative()
        .on_action(cx.listener({
            let (id, primary) = (id.clone(), v.primary.clone());
            let compared = !v.rows.is_empty();
            move |this, _: &CardPrimary, w, cx| {
                if compared {
                    on(this, CardCmd::Send(id.clone()), w, cx);
                } else if let Some(key) = &primary {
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
            let keys: Vec<String> = v.rows.iter().map(|r| r.key.clone()).collect();
            move |this, n: &CardChoose, w, cx| {
                if let Some(key) = keys.get(n.0) {
                    let (id, key) = (id.clone(), key.clone());
                    on(this, CardCmd::Choose { id, key }, w, cx);
                }
            }
        }))
        .on_action(cx.listener({
            let id = id.clone();
            let compared = !v.rows.is_empty();
            move |this, _: &CardLater, w, cx| {
                if compared {
                    on(this, CardCmd::Later(id.clone()), w, cx);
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
        .border_color(
            if focused || (v.kind == CardKind::Decision && v.resolved.is_none()) {
                theme.primary
            } else {
                theme.border
            },
        )
        .bg(theme.popover);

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
            .when(v.resolved.is_some(), |d| d.text_color(muted))
            .child(v.title.clone()),
    );
    if let Some(answer) = &v.answer {
        card = card.child(div().text_size(text::BODY).child(answer.clone()));
    }

    if !v.body.text.is_empty() {
        let mut body = markdown(&v.body.text, &format!("card-body-{}", v.id), theme);
        if v.body.truncated {
            body = body.child(div().text_color(theme.muted_foreground).child("\u{2026}"));
        }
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
            let chosen = v.chosen.as_deref() == Some(row.key.as_str());
            let (id, key) = (id.clone(), row.key.clone());
            let card_focus = focus.clone();
            rows = rows.child(render_row(&v.id, row, chosen, theme).on_click(cx.listener(
                move |this, event: &ClickEvent, w, cx| {
                    if matches!(event, ClickEvent::Mouse(_)) {
                        w.focus(&card_focus, cx);
                    }
                    let (id, key) = (id.clone(), key.clone());
                    on(this, CardCmd::Choose { id, key }, w, cx);
                },
            )));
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

    if let Some(done) = &v.resolved {
        let said = if v.kind == CardKind::Decision {
            "Answered"
        } else {
            "Resolved"
        };
        card = card.child(
            div()
                .min_w_0()
                .text_size(text::SMALL)
                .text_color(theme.muted_foreground)
                .child(format!("{said}: {done}")),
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

    let compared = !v.rows.is_empty();
    let act = |name: &str, label: SharedString, cmd: CardCmd, cx: &mut Context<V>| {
        Button::new(SharedString::from(format!("card-{name}-{}", v.id)))
            .small()
            .h(HIT_TARGET)
            .label(label)
            .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                on(this, cmd.clone(), w, cx);
            }))
    };
    if compared {
        if let Some(input) = ui.note {
            let back = focus.clone();
            card = card.child(
                div()
                    .on_action(cx.listener(move |_, _: &InputEscape, w, cx| w.focus(&back, cx)))
                    .child(Input::new(input).small()),
            );
        }
        let chosen = v
            .rows
            .iter()
            .find(|r| v.chosen.as_deref() == Some(r.key.as_str()));
        let effect = match chosen {
            Some(r) => r.effect.clone(),
            None => Some("Nothing is chosen yet.".to_owned()),
        };
        if let Some(effect) = effect {
            card = card.child(
                div()
                    .text_size(text::CAPTION)
                    .text_color(muted)
                    .child(effect),
            );
        }
    }

    let mut row = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(space::XS)
        .pt(space::XS);
    if v.expandable {
        row = row.child(
            Button::new(SharedString::from(format!("card-expand-{}", v.id)))
                .small()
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
    if compared {
        let label = v
            .rows
            .iter()
            .find(|r| v.chosen.as_deref() == Some(r.key.as_str()))
            .map(|r| r.label.clone());
        let none = label.is_none();
        let label = label.map_or_else(|| "Choose an option".into(), SharedString::from);
        row = row.child(
            act("primary", label, CardCmd::Send(id.clone()), cx)
                .primary()
                .disabled(none),
        );
        if v.agent {
            let cmd = CardCmd::Other(id.clone());
            row = row.child(
                act("other", "Something else".into(), cmd, cx)
                    .ghost()
                    .disabled(!v.noted),
            );
        }
        let later = if v.put_aside { "Bring back" } else { "Later" };
        row = row.child(act("later", later.into(), CardCmd::Later(id.clone()), cx).ghost());
    }
    let buttons = if compared { &[][..] } else { &v.options[..] };
    for (n, o) in buttons.iter().enumerate() {
        let (id, key) = (id.clone(), o.key.clone());
        let mut b = Button::new(SharedString::from(format!("card-{}-{}", v.id, o.key)))
            .small()
            .h(HIT_TARGET)
            .label(o.label.clone());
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
    if v.show_session
        && let Some(session) = v.session.clone()
    {
        let show = Button::new(SharedString::from(format!("card-show-session-{}", v.id)))
            .small()
            .h(HIT_TARGET)
            .label("Show Session")
            .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                cx.stop_propagation();
                on(this, CardCmd::ShowSession(session.clone()), w, cx);
            }));
        card = card.child(div().flex().child(show));
    }
    if v.can_open {
        row = row.child(
            Button::new(SharedString::from(format!("card-open-{}", v.id)))
                .small()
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
                    .small()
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
                    .small()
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
    if compared && v.agent {
        let cmd = CardCmd::Decline(id.clone());
        row = row.child(
            act("decline", "Decline".into(), cmd, cx)
                .ghost()
                .ml(space::DESTRUCTIVE),
        );
    }
    card.child(row)
        .children(pulse("card-pulse", ui.pulse, theme.success))
        .into_any_element()
}

pub(crate) fn markdown(text_md: &str, id: &str, theme: &Theme) -> gpui::Div {
    let doc = Doc::parse(text_md);
    let mut r = DocRender {
        theme,
        id,
        link_clicked: Rc::default(),
        on_action: None,
        on_link: None,
        on_diagram: None,
        editing: None,
        dir: None,
    };
    div().text_size(text::SMALL).child(render_doc(&doc, &mut r))
}

/// An option as a row: a radio mark, the label and the "Recommended" tag, then what it gives up
/// and gets. What it does shows below the rows once chosen. Agent text is drawn as plain text.
fn render_row(
    card: &str,
    row: &OptionRow,
    chosen: bool,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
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
    div()
        .id(SharedString::from(format!("card-row-{card}-{}", row.key)))
        .flex()
        .gap(space::SM)
        .p(space::SM)
        .rounded(radius::SM)
        .border_1()
        .border_color(if chosen { theme.primary } else { theme.border })
        .tab_index(0)
        .cursor_pointer()
        .focus_visible(|d| d.border_color(theme.ring))
        .child(
            div()
                .flex_none()
                .mt(px(3.0))
                .size(px(12.0))
                .rounded_full()
                .border_1()
                .border_color(if chosen { theme.primary } else { muted })
                .when(chosen, |d| d.bg(theme.primary)),
        )
        .child(lines)
}

/// The last two parts of `path`, with its line.
fn short_file(path: &str, line: Option<u32>) -> String {
    let mut parts: Vec<&str> = path.rsplit(['/', '\\']).take(2).collect();
    parts.reverse();
    let name = parts.join("/");
    line.map_or(name.clone(), |l| format!("{name}:{l}"))
}

/// The folded part, in place: the detail, a button per file, the diff and the image.
///
/// At `if e.diff && !session_open`: The sidebar would show other work than this card's once its
/// Session is gone.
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
        let missing = div()
            .text_size(text::CAPTION)
            .text_color(muted)
            .child("Image not available");
        out = out.child(match card_image(image) {
            Some(path) => div().w(image_width()).max_w_full().child(MarkdownImage {
                path,
                link: missing.into_any_element(),
            }),
            None => missing,
        });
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
    live: Entity<LivePanel>,
    view: PanelTarget,
    /// The chip the panel grew from; `None` when the Catch up button opened it.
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
    /// The Tickets whose usage line is grown into its counts.
    usage_open: HashSet<String>,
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
            }
            cx.notify();
        });
        let brief = cx.new(|_| BriefPanel::new(area.clone()));
        let live = cx.new(|cx| LivePanel::new(area.clone(), window, cx));
        Self {
            area,
            window,
            live,
            pressed_at: None,
            brief,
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
            usage_open: HashSet::new(),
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

    /// At `if target == PanelTarget::CatchUp && …`: The facts are read each time the view comes up,
    /// not while it stays.
    fn switch(&mut self, target: PanelTarget, cx: &mut Context<Self>) {
        if target == PanelTarget::CatchUp && !self.showing(target, cx) {
            self.brief.update(cx, BriefPanel::refresh);
        }
        if let PanelTarget::Cards(filter) = target {
            self.state.filter = filter;
            self.shown.clear();
        }
        self.view = target;
        let on = target == PanelTarget::Sessions;
        self.live.update(cx, |l, lcx| l.set_active(on, lcx));
        cx.notify();
    }

    /// Where the panel grown from a Session bar button hangs.
    pub fn pressed_at(&self) -> Option<Point<Pixels>> {
        self.pressed_at
    }

    /// Puts the keyboard on a card (tests).
    #[cfg(test)]
    pub fn focus_card(&self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.card_focus.get(id).expect("a drawn card").clone();
        window.focus(&focus, cx);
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
        v.show_session = v.facts.is_some()
            && c.session
                .as_ref()
                .is_some_and(|s| listed.contains(s.as_str()));
        v.unfolded = self.state.unfolded.contains(&c.id);
        v.chosen = self.state.chosen.get(&c.id).cloned();
        v.noted = self
            .notes
            .get(&c.id)
            .is_some_and(|(input, _)| !input.read(cx).value().trim().is_empty());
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
    ///
    /// At `let shown = matches!(self.scripts.remove(&id), …`: Read again next time, so a refused
    /// save shows what is there now.
    ///
    /// At `this.pulses.fire("counts");`: The card usually leaves the list, so the open count
    /// confirms it.
    pub fn handle(&mut self, cmd: CardCmd, cx: &mut Context<Self>) {
        match cmd {
            CardCmd::Option { id, key } => {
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
                if !self.state.collapse(&id) {
                    self.close(cx);
                }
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
        let chosen = self.state.chosen.get(id).map(String::as_str);
        let (key, text) = match cmd {
            CardCmd::Other(_) => outgoing(agent, None, &text, true)?,
            CardCmd::Decline(_) if agent => (
                DECLINE.to_owned(),
                outgoing(agent, Some(OTHER), &text, false)?.1,
            ),
            CardCmd::Decline(_) => return None,
            _ => outgoing(agent, chosen, &text, matches!(cmd, CardCmd::SendText(_)))?,
        };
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
        let input = cx
            .new(|cx| InputState::new(window, cx).placeholder("Add a note, or say something else"));
        let id = card.id.clone();
        let sub = cx.subscribe_in(
            &input,
            window,
            move |this, _, event, window, cx| match event {
                InputEvent::PressEnter {
                    secondary: true, ..
                } => this.on_card(CardCmd::SendText(id.clone()), window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        );
        self.notes.insert(card.id.clone(), (input.clone(), sub));
        Some(input)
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

    /// At `let focus = match &cmd`: What answers a card leaves the keyboard on it; a card put away
    /// takes it with it.
    pub(crate) fn on_card(&mut self, cmd: CardCmd, window: &mut Window, cx: &mut Context<Self>) {
        let escape = matches!(cmd, CardCmd::Escape(_));
        let focus = match &cmd {
            CardCmd::Later(_) | CardCmd::ShowSession(_) => Some(self.focus.clone()),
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
        let tabs = [
            ("Sessions", PanelTarget::Sessions, sessions),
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
        let fold_at = (!aside.is_empty()).then_some(after_open);
        let aside_count = aside.len();
        if self.state.show_put_aside {
            drawn.splice(after_open..after_open, aside);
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
            let note = self.note_for(c, window, cx);
            let view = self.view_of(c, now, listed, cx);
            let focus = self
                .card_focus
                .get(&c.id)
                .cloned()
                .unwrap_or_else(|| cx.focus_handle());
            let ui = CardUi {
                note: note.as_ref(),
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
            .child(scrolling(list))
            .into_any_element()
    }
}

/// A list that scrolls (and bounces) once it is taller than the panel allows.
pub(crate) fn scrolling(children: Vec<AnyElement>) -> impl IntoElement {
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
            PanelTarget::CatchUp => self.brief.clone().into_any_element(),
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

pub(crate) fn quiet(message: &'static str, theme: &Theme) -> AnyElement {
    div()
        .text_size(text::BODY)
        .text_color(theme.muted_foreground)
        .child(message)
        .into_any_element()
}
