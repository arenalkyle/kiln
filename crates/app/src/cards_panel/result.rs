use std::path::Path;

use gpui::accesskit::Role;
use gpui::{
    AnyElement, ClickEvent, Context, Div, FocusHandle, SharedString, Stateful, div, prelude::*, px,
    relative,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{Icon, Sizable, Theme};
use kiln_core::result_record::{PartState, Picture};

use super::answer::show_session;
use super::card::{DRAG_SLOP, copy_button, resolved_line};
use super::pr::tag;
use super::{CardCmd, CardHandler, CardWide};
use crate::cards_model::CardView;
use crate::image_view::{MarkdownImage, card_image};
use crate::motion::{pulse, wipe_in};
use crate::result_view::{BoxKind, PartRow, ResultView, changed_lines, number_lines};
use crate::selectable;
use crate::tokens::{HIT_TARGET, radius, space, text};
use crate::wide_view::{Shot, columns, picture_name};

pub(super) const PART_SHOTS: usize = 1 << 8;

fn part_shot(at: usize) -> usize {
    (at + 1) * PART_SHOTS
}

pub(super) fn shots(r: &ResultView) -> impl Iterator<Item = (usize, &Picture)> {
    let parts = r.parts.iter().flat_map(|p| {
        let pictures = p.content.pictures.iter().enumerate();
        pictures.map(|(n, picture)| (part_shot(p.at) + n, picture))
    });
    r.pictures.iter().enumerate().chain(parts)
}

pub(super) fn state_of(state: PartState) -> (&'static str, &'static str) {
    match state {
        PartState::Failed => ("Failed", "icons/triangle-alert.svg"),
        PartState::Open => ("Open", "icons/circle.svg"),
        PartState::Done => ("Done", "icons/check.svg"),
    }
}

pub(super) fn box_label(kind: BoxKind) -> &'static str {
    match kind {
        BoxKind::Pictures => "Pictures",
        BoxKind::Changed => "Changed",
        BoxKind::Numbers => "Numbers",
        BoxKind::Notes => "Notes",
        BoxKind::Parts => "Parts",
        BoxKind::Cost => "Cost",
        BoxKind::Checks => "Checks",
    }
}

pub(super) fn boxed(label: &str, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(space::XS)
        .p(space::MD)
        .rounded(radius::LG)
        .border_1()
        .border_color(theme.border)
        .child(
            div()
                .text_size(text::CAPTION)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child(label.to_owned()),
        )
}

pub(super) fn ticket_link<V: 'static>(
    card: &str,
    ticket: &str,
    theme: &Theme,
    cx: &mut Context<V>,
    on: CardHandler<V>,
) -> AnyElement {
    let id = ticket.to_owned();
    div()
        .flex_none()
        .text_color(theme.foreground)
        .child(
            Button::new(SharedString::from(format!("card-ticket-{card}")))
                .xsmall()
                .h(HIT_TARGET)
                .ghost()
                .label(ticket.to_owned())
                .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                    on(this, CardCmd::OpenTicket(id.clone()), w, cx);
                })),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_result<V: 'static>(
    mut card: Stateful<Div>,
    v: &CardView,
    r: &ResultView,
    pulsed: u64,
    focus: &FocusHandle,
    theme: &Theme,
    cx: &mut Context<V>,
    on: CardHandler<V>,
) -> AnyElement {
    let muted = theme.muted_foreground;
    let mut head = div()
        .flex()
        .items_center()
        .gap(space::SM)
        .text_size(text::CAPTION)
        .text_color(muted)
        .child(tag(v.label, theme));
    if let Some(ticket) = &r.ticket {
        head = head.child(ticket_link(&v.id, ticket, theme, cx, on));
    }
    if let Some(outcome) = r.outcome {
        head = head.child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(space::XS)
                .text_color(theme.foreground)
                .child(
                    Icon::empty()
                        .path("icons/triangle-alert.svg")
                        .text_color(theme.warning)
                        .xsmall(),
                )
                .child(outcome),
        );
    }
    let id = v.id.clone();
    card = card.on_action(cx.listener(move |this, _: &CardWide, w, cx| {
        on(this, CardCmd::Widen(id.clone()), w, cx);
    }));
    let id = v.id.clone();
    let word = if v.wide { "Narrower" } else { "Wider" };
    let widen = Button::new(SharedString::from(format!("card-wide-{}", v.id)))
        .xsmall()
        .h(HIT_TARGET)
        .my(px(-5.0))
        .ghost()
        .icon(Icon::empty().path("icons/maximize.svg"))
        .tab_stop(false)
        .tooltip(word)
        .accessibility_label(word)
        .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
            on(this, CardCmd::Widen(id.clone()), w, cx);
        }));
    head = head
        .child(div().flex_1())
        .child(widen)
        .child(copy_button(&v.id, cx, on))
        .child(div().flex_none().child(v.age.clone()));
    card = card.child(head).child(
        div()
            .min_w_0()
            .text_size(text::TITLE)
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .when(v.resolved.is_some(), |d| d.text_color(muted))
            .child(selectable::text("card-title", r.headline.clone())),
    );
    if let Some(message) = &r.message {
        card = card.child(plain("result-message", 0, message.clone()));
    }
    let leading: Vec<bool> = r
        .boxes
        .iter()
        .map(|k| matches!(k, BoxKind::Pictures | BoxKind::Changed))
        .collect();
    let (left, right) = if v.wide {
        columns(&r.boxes, &leading)
    } else {
        (r.boxes.clone(), Vec::new())
    };
    let mut drawn = Vec::new();
    for kind in left.iter().chain(&right) {
        let mut b = boxed(box_label(*kind), theme);
        match kind {
            BoxKind::Pictures => {
                b = b.children(pictures(v, &r.pictures, (0, 0), focus, theme, cx, on));
            }
            BoxKind::Changed => b = b.children(changed(&r.changed, theme)),
            BoxKind::Numbers => b = b.children(numbers(&r.numbers)),
            BoxKind::Notes => b = b.children(notes(&r.notes)),
            BoxKind::Parts => {
                if let Some(tree) = &r.tree {
                    b = b.child(fact("result-tree", 0, tree.clone(), theme));
                }
                let mut first = r.pictures.len();
                for part in &r.parts {
                    let n = part.at;
                    let base = (first, part_shot(n));
                    first += part.content.pictures.len();
                    let open = v.part_open == Some(n);
                    b = b.child(part_row(&v.id, n, part, open, focus, theme, cx, on));
                    if open {
                        b = b.child(wipe_in(
                            SharedString::from(format!("card-part-open-{}-{n}", v.id)),
                            part_body(v, n, part, base, focus, theme, cx, on),
                        ));
                    }
                }
            }
            BoxKind::Cost => b = b.children(totals("result-cost", &r.cost_lines, theme)),
            BoxKind::Checks => b = b.children(totals("result-check", &r.check_lines, theme)),
        }
        drawn.push(b);
    }
    if right.is_empty() {
        card = card.children(drawn);
    } else {
        let second = drawn.split_off(left.len());
        let column = |boxes: Vec<Div>| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(space::SM)
                .children(boxes)
        };
        card = card.child(
            div()
                .flex()
                .items_start()
                .gap(space::MD)
                .child(column(drawn))
                .child(column(second)),
        );
    }
    if let Some(facts) = &r.quiet_facts {
        card = card.child(fact("card-facts", 0, facts.clone(), theme));
    }
    if let Some(done) = &v.resolved {
        card = card
            .child(resolved_line(v.kind, done, theme))
            .child(div().flex().child(save_page(&v.id, cx, on)));
        return super::answer::render_answer(card, v, None, focus, theme, cx, on)
            .children(pulse("card-pulse", pulsed, theme.success))
            .into_any_element();
    }
    card.child(buttons(v, r, cx, on))
        .children(pulse("card-pulse", pulsed, theme.success))
        .into_any_element()
}

fn buttons<V: 'static>(
    v: &CardView,
    r: &ResultView,
    cx: &mut Context<V>,
    on: CardHandler<V>,
) -> Div {
    let button = |name: &str, label: &'static str, cmd: CardCmd, cx: &mut Context<V>| {
        Button::new(SharedString::from(format!("card-{}-{name}", v.id)))
            .small()
            .h(HIT_TARGET)
            .label(label)
            .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                on(this, cmd.clone(), w, cx);
            }))
    };
    let option = |key: &str| v.options.iter().any(|o| o.key == key);
    let answer = |key: &str| CardCmd::Option {
        id: v.id.clone(),
        key: key.to_owned(),
    };
    let mut row = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(space::XS)
        .pt(space::XS);
    if option("dismiss") {
        row = row.child(button("dismiss", "Got it", answer("dismiss"), cx).primary());
    }
    if r.diff {
        let cmd = CardCmd::OpenDiff(v.id.clone());
        row = row.child(button("diff", "Open diff", cmd, cx).ghost());
    }
    if option("attach") {
        let cmd = answer("attach");
        row = row.child(button("attach", "Attach to Working Doc", cmd, cx).ghost());
    }
    row.child(save_page(&v.id, cx, on))
        .children(show_session(v, cx, on))
}

fn save_page<V: 'static>(card: &str, cx: &mut Context<V>, on: CardHandler<V>) -> Button {
    let id = card.to_owned();
    Button::new(SharedString::from(format!("card-page-{card}")))
        .small()
        .h(HIT_TARGET)
        .ghost()
        .label("Save as page")
        .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
            cx.stop_propagation();
            on(this, CardCmd::SavePage(id.clone()), w, cx);
        }))
}

fn plain(id: &'static str, n: usize, line: String) -> Div {
    div()
        .min_w_0()
        .text_size(text::BODY)
        .child(selectable::text((id, n), line))
}

fn fact(id: &'static str, n: usize, line: String, theme: &Theme) -> Div {
    div()
        .min_w_0()
        .text_size(text::CAPTION)
        .text_color(theme.muted_foreground)
        .child(selectable::text((id, n), line))
}

fn pictures<V: 'static>(
    v: &CardView,
    pictures: &[Picture],
    (first, shot): (usize, usize),
    focus: &FocusHandle,
    theme: &Theme,
    cx: &mut Context<V>,
    on: CardHandler<V>,
) -> Vec<Div> {
    let shown = |file: &str| {
        let name = div()
            .text_size(text::CAPTION)
            .text_color(theme.muted_foreground)
            .child(picture_name(Path::new(file)));
        div().w_full().min_w_0().child(match card_image(file) {
            Some(path) => MarkdownImage {
                path,
                link: name.into_any_element(),
            }
            .into_any_element(),
            None => name.into_any_element(),
        })
    };
    let side = |title: &'static str, file: &str, grown: bool| {
        div()
            .when(!grown, |d| d.flex_1())
            .min_w_0()
            .flex()
            .flex_col()
            .gap(space::XS)
            .child(
                div()
                    .text_size(text::CAPTION)
                    .text_color(theme.muted_foreground)
                    .child(title),
            )
            .child(shown(file))
    };
    pictures
        .iter()
        .enumerate()
        .map(|(n, picture)| {
            let index = shot + n;
            let grown = v.grown == Some(index);
            let (drawn, caption) = match picture {
                Picture::One { file, caption } => (shown(file), caption),
                Picture::Pair {
                    before,
                    after,
                    caption,
                } => (
                    div()
                        .flex()
                        .when(grown, |d| d.flex_col())
                        .gap(space::SM)
                        .child(side("Before", before, grown))
                        .child(side("After", after, grown)),
                    caption,
                ),
            };
            let spoken = if caption.is_empty() {
                format!("Picture {}", first + n + 1)
            } else {
                caption.clone()
            };
            let (card, card_focus) = (v.id.clone(), focus.clone());
            let stop = div()
                .id(SharedString::from(format!("card-shot-{}-{index}", v.id)))
                .role(Role::Button)
                .aria_label(SharedString::from(spoken))
                .tab_index(0)
                .rounded(radius::SM)
                .border_1()
                .border_color(gpui::transparent_black())
                .cursor_pointer()
                .focus_visible(|d| d.border_color(theme.ring))
                .child(drawn)
                .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                    if matches!(event, ClickEvent::Mouse(_)) {
                        w.focus(&card_focus, cx);
                    }
                    let shot = Shot {
                        card: card.clone(),
                        index,
                    };
                    on(this, CardCmd::Press(shot), w, cx);
                }));
            let block = div().flex().flex_col().gap(space::XS).child(stop);
            if caption.is_empty() {
                block
            } else {
                block.child(plain("result-caption", n, caption.clone()))
            }
        })
        .collect()
}

fn changed(lines: &[(char, String)], theme: &Theme) -> Vec<Div> {
    lines
        .iter()
        .enumerate()
        .map(|(n, (mark, line))| {
            let (name, color) = match mark {
                '+' => ("Added", theme.success),
                '-' => ("Removed", theme.danger),
                _ => ("Changed", theme.muted_foreground),
            };
            div()
                .flex()
                .gap(space::SM)
                .child(
                    div()
                        .id(("result-mark", n))
                        .role(Role::Group)
                        .aria_label(name)
                        .flex_none()
                        .w(px(12.0))
                        .text_size(text::BODY)
                        .text_color(color)
                        .child(mark.to_string()),
                )
                .child(plain("result-changed", n, line.clone()).flex_1())
        })
        .collect()
}

fn numbers(lines: &[(String, String)]) -> Vec<Div> {
    lines
        .iter()
        .enumerate()
        .map(|(n, (label, value))| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(space::SM)
                .child(plain("result-number", n, label.clone()))
                .child(
                    div()
                        .text_size(text::TITLE)
                        .child(selectable::text(("result-value", n), value.clone())),
                )
        })
        .collect()
}

fn notes(notes: &[String]) -> Vec<Div> {
    let notes = notes.iter().enumerate();
    notes
        .map(|(n, note)| plain("result-note", n, note.clone()))
        .collect()
}

fn totals(id: &'static str, lines: &[(String, String)], theme: &Theme) -> Vec<Div> {
    lines
        .iter()
        .enumerate()
        .map(|(n, (name, value))| {
            div()
                .flex()
                .gap(space::SM)
                .child(fact(id, 2 * n, name.clone(), theme).flex_1())
                .child(fact(id, 2 * n + 1, value.clone(), theme))
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn part_row<V: 'static>(
    card: &str,
    n: usize,
    part: &PartRow,
    open: bool,
    focus: &FocusHandle,
    theme: &Theme,
    cx: &mut Context<V>,
    on: CardHandler<V>,
) -> Stateful<Div> {
    let (word, icon) = state_of(part.state);
    let color = match part.state {
        PartState::Failed => theme.danger,
        PartState::Open => theme.muted_foreground,
        PartState::Done => theme.success,
    };
    let headline = part.content.headline.clone();
    let spoken = format!("{word} {}, {headline}", part.name);
    let (id, card_focus) = (card.to_owned(), focus.clone());
    div()
        .id(SharedString::from(format!("card-part-{card}-{n}")))
        .role(Role::Button)
        .aria_label(SharedString::from(spoken))
        .aria_expanded(open)
        .tab_index(0)
        .flex()
        .items_center()
        .gap(space::SM)
        .min_h(HIT_TARGET)
        .px(space::XS)
        .rounded(radius::SM)
        .border_1()
        .border_color(gpui::transparent_black())
        .cursor_pointer()
        .focus_visible(|d| d.border_color(theme.ring))
        .child(Icon::empty().path(icon).text_color(color).xsmall())
        .child(
            div()
                .flex_none()
                .text_size(text::CAPTION)
                .text_color(theme.muted_foreground)
                .child(word),
        )
        .debug_selector(|| "result-part-row".to_owned())
        .child(
            div()
                .debug_selector(|| "result-part-name".to_owned())
                .min_w_0()
                .max_w(relative(0.5))
                .overflow_hidden()
                .text_size(text::BODY)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(selectable::text(("result-part", n), part.name.clone())),
        )
        .child(
            plain("result-headline", n, headline)
                .debug_selector(|| "result-part-headline".to_owned())
                .flex_1(),
        )
        .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
            if let ClickEvent::Mouse(m) = event {
                w.focus(&card_focus, cx);
                let moved = m.up.position - m.down.position;
                let dragged = moved.x.abs() > DRAG_SLOP || moved.y.abs() > DRAG_SLOP;
                if dragged || selectable::selecting(w, cx) {
                    return;
                }
            }
            let id = id.clone();
            on(this, CardCmd::TogglePart { id, index: n }, w, cx);
        }))
}

#[allow(clippy::too_many_arguments)]
fn part_body<V: 'static>(
    v: &CardView,
    n: usize,
    part: &PartRow,
    base: (usize, usize),
    focus: &FocusHandle,
    theme: &Theme,
    cx: &mut Context<V>,
    on: CardHandler<V>,
) -> Stateful<Div> {
    let mut body = div()
        .id(("card-part-body", n))
        .flex()
        .flex_col()
        .gap(space::XS)
        .pl(space::LG)
        .children(pictures(
            v,
            &part.content.pictures,
            base,
            focus,
            theme,
            cx,
            on,
        ))
        .children(changed(&changed_lines(&part.content), theme))
        .children(numbers(&number_lines(&part.content)))
        .children(notes(&part.content.notes));
    if let Some(facts) = &part.facts {
        body = body.child(fact("result-part-facts", n, facts.clone(), theme));
    }
    body
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use gpui::{Render, TestAppContext, Window};
    use gpui_component::ActiveTheme as _;
    use kiln_core::result_record::Content;

    use super::*;

    struct LongPart {
        focus: FocusHandle,
    }

    impl Render for LongPart {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let part = PartRow {
                name: "x".repeat(80),
                state: PartState::Done,
                content: Content {
                    headline: "Retries back off".to_owned(),
                    ..Content::default()
                },
                facts: None,
                at: 0,
            };
            let theme = cx.theme().clone();
            let row = part_row(
                "c",
                0,
                &part,
                false,
                &self.focus,
                &theme,
                cx,
                |_, _, _, _| {},
            );
            div().w(px(430.)).child(row)
        }
    }

    #[gpui::test]
    fn a_long_part_name_stays_inside_its_row(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (_, cx) = cx.add_window_view(|_, cx| LongPart {
            focus: cx.focus_handle(),
        });
        cx.run_until_parked();
        let row = cx.debug_bounds("result-part-row").expect("the row");
        let name = cx.debug_bounds("result-part-name").expect("the name");
        let headline = cx.debug_bounds("result-part-headline").expect("headline");
        assert!(name.right() <= row.right(), "{name:?} {row:?}");
        assert!(headline.right() <= row.right(), "{headline:?} {row:?}");
        assert!(headline.size.width >= row.size.width / 4., "{headline:?}");
    }
}
