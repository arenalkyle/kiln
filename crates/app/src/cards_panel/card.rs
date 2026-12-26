//! How a card is drawn.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, KeyDownEvent, KeyUpEvent,
    ScrollHandle, SharedString, Window, div, prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::InputState;
use gpui_component::{ActiveTheme, Selectable, Sizable, Theme};
use kiln_core::cards::CardKind;
use kiln_core::md::Doc;

use super::answer::render_answer;
use super::evidence::render_evidence;
use super::pr::tag;
use super::proposal::render_proposal;
use super::result::render_result;
use super::{
    CardChat, CardChoose, CardCmd, CardCopy, CardEscape, CardHandler, CardLater, CardPrimary,
    CardScroll,
};
use crate::cards_model::{CardView, OptionRow, ScriptView};
use crate::markdown::{DocRender, render_doc};
use crate::motion::{pulse, wipe_in};
use crate::selectable;
use crate::tokens::{HIT_TARGET, radius, space, text};

/// How far the pointer may move between press and release and still click an option.
pub(super) const DRAG_SLOP: gpui::Pixels = px(2.0);

/// What a card draws besides its view.
pub struct CardUi<'a> {
    /// The text box of an agent's card.
    pub note: Option<&'a Entity<InputState>>,
    /// See [`Pulses::count`].
    pub pulse: u64,
    /// Where a proposal's draft is scrolled to.
    pub scroll: Option<&'a ScrollHandle>,
    /// The box for a proposal's new name.
    pub name: Option<&'a Entity<InputState>>,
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
            let pr = v.pr.is_some();
            move |this, _: &CardPrimary, w, cx| {
                if pr {
                    // To the key listener below, which knows a held key from a press.
                    cx.propagate();
                } else if compared {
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
            let proposed = v.proposal.as_ref().is_some_and(|p| p.open);
            let later = !v.rows.is_empty() || v.pr.is_some() || proposed;
            move |this, _: &CardLater, w, cx| {
                if later {
                    on(this, CardCmd::Later(id.clone()), w, cx);
                }
            }
        }))
        .on_action(cx.listener({
            let id = id.clone();
            move |this, _: &CardEscape, w, cx| on(this, CardCmd::Escape(id.clone()), w, cx)
        }))
        // Merge takes two presses, so a held key is not one. `is_held` does not say so
        // everywhere (X11 sends repeats as new presses), so the releases are watched too.
        .on_key_down(cx.listener({
            let (id, seen) = (id.clone(), v.pr.as_ref().map(|p| p.seen.clone()));
            let focus = focus.clone();
            move |this, ev: &KeyDownEvent, w, cx| {
                let Some(seen) = seen.clone() else {
                    return;
                };
                if ev.is_held || ev.keystroke.modifiers.modified() || !focus.is_focused(w) {
                    return;
                }
                let id = id.clone();
                match ev.keystroke.key.as_str() {
                    "m" => on(this, CardCmd::Merge { id, seen }, w, cx),
                    "enter" => on(this, CardCmd::Confirm { id, seen }, w, cx),
                    _ => {}
                }
            }
        }))
        .on_action(cx.listener({
            let (id, proposed) = (id.clone(), v.proposal.as_ref().is_some_and(|p| p.open));
            move |this, scroll: &CardScroll, w, cx| {
                if proposed {
                    let id = id.clone();
                    on(this, CardCmd::Scroll { id, by: scroll.0 }, w, cx);
                } else {
                    cx.propagate();
                }
            }
        }))
        .on_key_up(cx.listener({
            let heeds = v.pr.is_some() || v.proposal.as_ref().is_some_and(|p| p.open);
            move |this, ev: &KeyUpEvent, w, cx| {
                let key = match ev.keystroke.key.as_str() {
                    "m" => "m",
                    "enter" => "enter",
                    "space" => "space",
                    _ => return,
                };
                if heeds {
                    on(this, CardCmd::Released(key), w, cx);
                }
            }
        }))
        .on_action(cx.listener({
            let (id, pr) = (id.clone(), v.pr.is_some());
            move |this, _: &CardChat, w, cx| {
                if pr {
                    on(this, CardCmd::Chat(id.clone()), w, cx);
                }
            }
        }))
        // The copy key on a focused card copies it all; selected text still comes first.
        .on_action(cx.listener({
            let id = id.clone();
            move |this, _: &CardCopy, w, cx| {
                if selectable::selecting(w, cx) {
                    cx.propagate();
                } else {
                    on(this, CardCmd::CopyText(id.clone()), w, cx);
                }
            }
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

    if let Some(r) = &v.result {
        return render_result(card, v, r, ui.pulse, focus, theme, cx, on);
    }
    let muted = theme.muted_foreground;
    let mut head = div()
        .flex()
        .items_center()
        .gap(space::SM)
        .text_size(text::CAPTION)
        .text_color(muted);
    head = head.child(tag(v.label, theme));
    if v.chatting {
        head = head.child(
            div()
                .flex_none()
                .text_color(theme.foreground)
                .child("In conversation"),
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
        None => head.child(
            div()
                .min_w_0()
                .child(selectable::text("card-who", v.who.clone())),
        ),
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
        .child(copy_button(&v.id, cx, on))
        .child(div().flex_none().child(v.age.clone()));
    card = card.child(head).child(
        div()
            .min_w_0()
            .text_size(text::TITLE)
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .when(v.resolved.is_some(), |d| d.text_color(muted))
            .child(selectable::text("card-title", v.title.clone())),
    );
    if let Some(answer) = &v.answer {
        card = card.child(
            div()
                .text_size(text::BODY)
                .child(selectable::text("card-answer", answer.clone())),
        );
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
    if let Some(p) = &v.proposal {
        card = card.child(render_proposal(&v.id, p, ui.scroll, ui.name, theme, cx, on));
    }
    if let Some(f) = &v.facts {
        card = card.child(
            div()
                .text_size(text::CAPTION)
                .text_color(theme.muted_foreground)
                .child(selectable::text("card-facts", f.clone())),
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
                    if let ClickEvent::Mouse(m) = event {
                        w.focus(&card_focus, cx);
                        // A drag is not a click, whether or not it caught any text.
                        let moved = m.up.position - m.down.position;
                        let dragged = moved.x.abs() > DRAG_SLOP || moved.y.abs() > DRAG_SLOP;
                        if dragged || selectable::selecting(w, cx) {
                            return;
                        }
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
        card = card.child(resolved_line(v.kind, done, theme));
    }
    if let Some(d) = &v.delivery {
        card = card.child(
            div()
                .id(SharedString::from(format!("card-delivery-{}", v.id)))
                .text_size(text::CAPTION)
                .text_color(if d.sent { theme.success } else { theme.warning })
                .child(selectable::text("card-delivery-text", d.label.clone())),
        );
    }

    render_answer(card, v, ui.note, focus, theme, cx, on)
        .children(pulse("card-pulse", ui.pulse, theme.success))
        .into_any_element()
}

pub(super) fn copy_button<V: 'static>(
    card: &str,
    cx: &mut Context<V>,
    on: CardHandler<V>,
) -> Button {
    let id = card.to_owned();
    Button::new(SharedString::from(format!("card-copy-{card}")))
        .xsmall()
        .h(HIT_TARGET)
        // A taller target than the line, without moving what is below.
        .my(px(-5.0))
        .ghost()
        .label("Copy")
        // For the pointer, like the selection: Tab goes on to the card's own controls.
        .tab_stop(false)
        .tooltip("Copy the card's text")
        .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
            on(this, CardCmd::CopyText(id.clone()), w, cx);
        }))
}

pub(super) fn resolved_line(kind: CardKind, done: &str, theme: &Theme) -> gpui::Div {
    let said = if kind == CardKind::Decision {
        "Answered"
    } else {
        "Resolved"
    };
    div()
        .min_w_0()
        .text_size(text::SMALL)
        .text_color(theme.muted_foreground)
        .child(selectable::text("card-resolved", format!("{said}: {done}")))
}

pub(crate) fn markdown(text_md: &str, id: &str, theme: &Theme) -> gpui::Div {
    let doc = Doc::parse(text_md);
    let mut r = DocRender {
        theme,
        id,
        link_clicked: Rc::default(),
        on_action: None,
        on_link: None,
        on_diagram: Some(Rc::new(|source: &str, cx: &mut App| {
            let dark = cx.theme().is_dark();
            if let Err(e) = crate::webview::open_diagram(source, dark) {
                eprintln!("kiln: diagram: {e}");
            }
        })),
        editing: None,
        dir: None,
        selectable: true,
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
                .child(selectable::text("row-label", row.label.clone())),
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
            let line = selectable::text("row-gives", format!("Gives up {gives}"));
            trade = trade.child(div().min_w_0().child(line));
        }
        if let Some(gets) = &row.gets {
            let line = selectable::text("row-gets", format!("Gets {gets}"));
            trade = trade.child(div().min_w_0().child(line));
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

/// Every line of the command, as plain text that wraps: no markdown, no line limit, no
/// ellipsis. What is drawn here is what "Save Script" writes.
fn render_script(script: &ScriptView, theme: &Theme) -> AnyElement {
    let note = |id: usize, text: String, color| {
        div()
            .text_size(text::CAPTION)
            .text_color(color)
            .child(selectable::text(("script-note", id), text))
            .into_any_element()
    };
    match script {
        ScriptView::Loading => note(
            0,
            "Reading the command\u{2026}".into(),
            theme.muted_foreground,
        ),
        ScriptView::Unavailable(e) => note(0, format!("Cannot show it: {e}"), theme.warning),
        ScriptView::Ready(steps) => {
            let mut list = div().flex().flex_col().gap(space::XS).w_full().min_w_0();
            for (n, step) in steps.iter().enumerate() {
                list = list
                    .child(note(
                        n,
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
                            .child(selectable::text(
                                ("script-step", n),
                                step.text.replace('\t', "    "),
                            )),
                    );
            }
            list.into_any_element()
        }
    }
}
