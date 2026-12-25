//! A card's evidence.

use std::path::PathBuf;

use gpui::{ClickEvent, Context, SharedString, div, prelude::*};
use gpui_component::button::Button;
use gpui_component::{Sizable, Theme};

use super::card::markdown;
use super::{CardCmd, CardHandler, image_width};
use crate::cards_model::EvidenceView;
use crate::image_view::{MarkdownImage, card_image};
use crate::selectable;
use crate::tokens::{HIT_TARGET, space, text};

/// The last two parts of `path`, with its line.
pub(super) fn short_file(path: &str, line: Option<u32>) -> String {
    let mut parts: Vec<&str> = path.rsplit(['/', '\\']).take(2).collect();
    parts.reverse();
    let name = parts.join("/");
    line.map_or(name.clone(), |l| format!("{name}:{l}"))
}

/// The folded part, in place: the detail, a button per file, the diff and the image.
///
/// At `if e.diff && !session_open`: The sidebar would show other work than this card's once its
/// Session is gone.
pub(super) fn render_evidence<V: 'static>(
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
    if let Some(mock) = &e.mock {
        let path = PathBuf::from(&mock.path);
        let open = Button::new(SharedString::from(format!("card-mock-{card}")))
            .xsmall()
            .h(HIT_TARGET)
            .label("Open mock-up")
            .tooltip(mock.path.clone())
            .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                on(this, CardCmd::OpenMock(path.clone()), w, cx);
            }));
        out = out.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(space::SM)
                .text_size(text::SMALL)
                .child(div().min_w_0().child(selectable::text(
                    SharedString::from(format!("card-mock-title-{card}")),
                    mock.title.clone(),
                )))
                .child(open),
        );
    }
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
