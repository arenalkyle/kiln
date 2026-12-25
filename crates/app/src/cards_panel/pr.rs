//! The tag of every card, and what a pull request card draws under its sentence.

use gpui::{ClickEvent, Context, Div, ElementId, SharedString, Stateful, div, prelude::*, px};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{Disableable, Icon, Sizable, Theme};
use kiln_core::cards::Label;
use kiln_core::pr_card;

use super::{CardCmd, CardHandler, image_width};
use crate::cards_model::{CardView, PrLines, picture_width, pr_says};
use crate::image_view::{MarkdownImage, card_image};
use crate::selectable;
use crate::tokens::{HIT_TARGET, radius, space, text};

/// The word and the icon of a label.
pub(super) fn label_of(label: Label) -> (&'static str, &'static str) {
    match label {
        Label::Decision => ("Decision", "icons/hand.svg"),
        Label::Pr => ("Pull request", "icons/file-diff.svg"),
        Label::Finding => ("Finding", "icons/search.svg"),
        Label::Script => ("Script", "icons/square-terminal.svg"),
        Label::Skill => ("Skill", "icons/book-open.svg"),
        Label::Hook => ("Hook", "icons/settings.svg"),
        Label::Result => ("Result", "icons/check.svg"),
    }
}

/// The small tag that says what a card is.
pub(super) fn tag(label: Label, theme: &Theme) -> Div {
    let (word, icon) = label_of(label);
    let color = if matches!(label, Label::Result) {
        theme.muted_foreground
    } else {
        theme.primary
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(space::XS)
        .px(space::XS)
        .rounded(radius::SM)
        .border_1()
        .border_color(theme.border)
        .text_color(color)
        .child(Icon::empty().path(icon).xsmall())
        .child(word)
}

/// Before and After, side by side while there is room. A click grows them in place.
fn pictures<V: 'static>(
    v: &CardView,
    pr: &PrLines,
    theme: &Theme,
    cx: &mut Context<V>,
    on: CardHandler<V>,
) -> Option<Stateful<Div>> {
    if pr.before.is_none() && pr.after.is_none() {
        return None;
    }
    let gap = f32::from(space::SM);
    let width = picture_width(f32::from(image_width()), gap, v.expanded);
    let muted = theme.muted_foreground;
    let caption = move |words: &'static str| {
        div()
            .text_size(text::CAPTION)
            .text_color(muted)
            .child(words)
    };
    let one = |words: &'static str, path: &Option<String>| {
        path.as_ref().map(|path| {
            let missing = caption("Picture not shown");
            div()
                .flex()
                .flex_col()
                .gap(space::XS)
                .w(px(width))
                .child(caption(words))
                .child(match card_image(path) {
                    Some(path) => div().child(MarkdownImage {
                        path,
                        link: missing.into_any_element(),
                    }),
                    None => missing,
                })
        })
    };
    let ring = theme.primary;
    let id = v.id.clone();
    Some(
        div()
            .id(ElementId::Name(SharedString::from(format!(
                "card-pictures-{}",
                v.id
            ))))
            .flex()
            .flex_wrap()
            .items_start()
            .gap(space::SM)
            .rounded(radius::SM)
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(move |d| d.border_color(ring))
            .tab_index(0)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                on(this, CardCmd::ToggleExpand(id.clone()), w, cx);
            }))
            .children(one("Before", &pr.before))
            .children(one("After", &pr.after)),
    )
}

/// Adds the pictures, the facts, what the chosen button does and the buttons.
pub(super) fn render_pr<V: 'static>(
    mut card: Stateful<Div>,
    v: &CardView,
    pr: &PrLines,
    theme: &Theme,
    cx: &mut Context<V>,
    on: CardHandler<V>,
) -> Stateful<Div> {
    let caption = |id: &'static str, words: String, color| {
        div()
            .min_w_0()
            .text_size(text::CAPTION)
            .text_color(color)
            .child(selectable::text(id, words))
    };
    let muted = theme.muted_foreground;
    card = card.children(pictures(v, pr, theme, cx, on)).child(caption(
        "pr-facts",
        pr.facts.clone(),
        muted,
    ));
    if let Some(why) = &pr.blocked {
        let why = format!("Merge is off: {why}");
        card = card.child(caption("pr-blocked", why, theme.warning));
    }
    for (id, said) in [("pr-note", &pr.note), ("pr-trouble", &pr.trouble)] {
        if let Some(said) = said {
            card = card.child(caption(id, said.clone(), theme.warning));
        }
    }
    if let Some(says) = pr_says(pr, &v.options, v.chosen.as_deref()) {
        card = card.child(caption("pr-says", says, muted));
    }

    let button = |name: &str, label: &'static str, cmd: CardCmd, cx: &mut Context<V>| {
        Button::new(SharedString::from(format!("card-{name}-{}", v.id)))
            .small()
            .h(HIT_TARGET)
            .label(label)
            .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                on(this, cmd.clone(), w, cx);
            }))
    };
    let option = |key: &str| CardCmd::Option {
        id: v.id.clone(),
        key: key.to_owned(),
    };
    // Pointing at a button says above what it does.
    let pointed = |name: &str, key: &'static str, b: Button, cx: &mut Context<V>| {
        let id = v.id.clone();
        div()
            .id(SharedString::from(format!("card-point-{name}-{}", v.id)))
            .on_hover(cx.listener(move |this, over: &bool, w, cx| {
                if *over {
                    let (id, key) = (id.clone(), key.to_owned());
                    on(this, CardCmd::Choose { id, key }, w, cx);
                }
            }))
            .child(b)
    };
    let shown = CardCmd::MergeShown {
        id: v.id.clone(),
        seen: pr.seen.clone(),
    };
    let merge = button("merge", "Merge", shown, cx)
        .primary()
        .disabled(pr.busy || pr.blocked.is_some());
    let chat = button("chat", "Chat", CardCmd::Chat(v.id.clone()), cx).ghost();
    let later = if v.put_aside { "Bring back" } else { "Later" };
    let later = button("later", later, CardCmd::Later(v.id.clone()), cx).ghost();
    let discard = button("discard", "Discard", option(pr_card::DISCARD), cx)
        .ghost()
        .disabled(pr.busy);
    let row = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(space::XS)
        .pt(space::XS)
        .child(pointed("merge", pr_card::MERGE, merge, cx))
        .child(pointed("chat", pr_card::CHAT, chat, cx))
        .child(later)
        .child(pointed("discard", pr_card::DISCARD, discard, cx).ml(space::DESTRUCTIVE));
    card.child(row)
}
