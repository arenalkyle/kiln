//! A card's text box and buttons.

use gpui::{
    ClickEvent, Context, Div, Entity, FocusHandle, KeyDownEvent, SharedString, Stateful, div,
    prelude::*,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Escape as InputEscape, Input, InputState};
use gpui_component::{Disableable, Sizable, Theme};
use kiln_core::cards::CardKind;
use kiln_core::scripts::card as script;

use super::{CardCmd, CardHandler};
use crate::cards_model::{CardView, is_save};
use crate::selectable;
use crate::tokens::{HIT_TARGET, space, text};

pub(super) fn show_session<V: 'static>(
    v: &CardView,
    cx: &mut Context<V>,
    on: CardHandler<V>,
) -> Option<Button> {
    let session = v.session.clone().filter(|_| v.show_session)?;
    Some(
        Button::new(SharedString::from(format!("card-show-session-{}", v.id)))
            .small()
            .h(HIT_TARGET)
            .label("Show Session")
            .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                cx.stop_propagation();
                on(this, CardCmd::ShowSession(session.clone()), w, cx);
            })),
    )
}

const SEND_KEY: &str = if cfg!(target_os = "macos") {
    "Cmd+Enter"
} else {
    "Ctrl+Enter"
};

fn key_hint(key: &'static str) -> Div {
    div().text_size(text::CAPTION).opacity(0.7).child(key)
}

/// Adds to `card` what answers it.
///
/// At `let leads = match &v.primary`: One primary action per card: the recommended one, which Enter
/// also picks. A Script card has no Enter, so its first button leads.
pub(super) fn render_answer<V: 'static>(
    mut card: Stateful<Div>,
    v: &CardView,
    note: Option<&Entity<InputState>>,
    focus: &FocusHandle,
    theme: &Theme,
    cx: &mut Context<V>,
    on: CardHandler<V>,
) -> Stateful<Div> {
    if let Some(pr) = &v.pr {
        return super::pr::render_pr(card, v, pr, theme, cx, on);
    }
    let id = v.id.clone();
    let muted = theme.muted_foreground;
    let compared = !v.rows.is_empty();
    let proposal = v.proposal.as_ref().filter(|p| p.open);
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
        if let Some(input) = note {
            let back = focus.clone();
            card = card.child(
                div()
                    .on_action(cx.listener(move |_, _: &InputEscape, w, cx| w.focus(&back, cx)))
                    .child(
                        Input::new(input).small().suffix(
                            div()
                                .text_size(text::CAPTION)
                                .text_color(muted)
                                .child(SEND_KEY),
                        ),
                    ),
            );
        }
        if v.chosen.is_none() {
            card = card.child(
                div()
                    .text_size(text::CAPTION)
                    .text_color(muted)
                    .child(selectable::text("card-effect", "Nothing is chosen yet.")),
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
                .disabled(none)
                .child(key_hint("Enter")),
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
        row = row.child(
            act("later", later.into(), CardCmd::Later(id.clone()), cx)
                .ghost()
                .child(key_hint("L")),
        );
    } else if proposal.is_some() {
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
        let save = proposal.filter(|_| is_save(&o.key));
        let fingerprint = save.and_then(|p| p.preview.as_ref().map(|p| p.fingerprint));
        let b = b
            .disabled(match save {
                Some(p) => !p.allows(&o.key),
                None => proposal.is_some_and(|p| p.busy),
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                let (id, key) = (id.clone(), key.clone());
                let cmd = match fingerprint {
                    Some(fingerprint) => CardCmd::Save {
                        id,
                        key,
                        fingerprint,
                    },
                    None => CardCmd::Option { id, key },
                };
                on(this, cmd, w, cx);
            }));
        row = if save.is_some() {
            row.child(div().child(b).capture_key_down(cx.listener(
                move |this, ev: &KeyDownEvent, w, cx| {
                    let key = match ev.keystroke.key.as_str() {
                        "enter" => "enter",
                        "space" => "space",
                        _ => return,
                    };
                    let held = ev.is_held;
                    on(this, CardCmd::Pressed { key, held }, w, cx);
                },
            )))
        } else {
            row.child(b)
        };
    }
    if let Some(show) = show_session(v, cx, on) {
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
}
