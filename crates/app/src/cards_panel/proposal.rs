//! A proposal card's draft (54.2): what saving it writes, in one scrolling box. Saving is offered
//! only once the end of that box was on screen.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

use gpui::{
    Bounds, ClickEvent, Context, Div, ElementId, Entity, Pixels, ScrollHandle, SharedString,
    canvas, div, prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Input, InputState};
use gpui_component::{Sizable, Theme};
use kiln_core::cards::Card;
use kiln_core::dirs::Dirs;
use kiln_core::proposals::{self, Destination};
use kiln_core::review::deliver::clean;
use kiln_core::scripts::card as script;

use super::{CardCmd, CardHandler};
use crate::cards_model::{Part, Preview, ProposalView};
use crate::selectable;
use crate::tokens::{HIT_TARGET, radius, space, text};

/// The height of the box the draft scrolls in.
const BOX_HEIGHT: Pixels = px(280.0);
/// The most of a file already there that is shown.
const TAKEN_CHARS: usize = 32_000;

/// What `card` would write under `name` (the user's new one), read now. `user_dir` is
/// [`proposals::user_config`].
pub(super) fn read_preview(
    dirs: &Dirs,
    card: &Card,
    name: Option<&str>,
    user_dir: Option<&Path>,
) -> Preview {
    let mut preview = Preview {
        name: name.map(str::to_owned),
        rename: name.is_some(),
        ..Preview::default()
    };
    if script::is_script(card) {
        match script::steps_of(dirs, card) {
            Ok(steps) => {
                for (n, step) in steps.iter().enumerate() {
                    let head = format!("Step {} of {} \u{b7} {}", n + 1, steps.len(), step.tool);
                    preview.parts.push(Part::Note(head));
                    preview.parts.push(Part::Text(step.text.clone()));
                }
                preview.save.push(script::SAVE.to_owned());
            }
            Err(e) => preview
                .parts
                .push(Part::Note(format!("Cannot show it: {e}"))),
        }
    } else {
        add_saves(&mut preview, card, name, user_dir);
    }
    let mut hash = DefaultHasher::new();
    (&preview.name, &preview.parts, &preview.save).hash(&mut hash);
    preview.fingerprint = hash.finish();
    preview
}

/// For each place the card offers: every file and command saving there writes.
fn add_saves(preview: &mut Preview, card: &Card, name: Option<&str>, user_dir: Option<&Path>) {
    if card.meta["what"] == proposals::Kind::Hook.as_str() {
        let said = |key: &str| card.meta[key].as_str().unwrap_or_default();
        let mut head = format!("Event: {}", said("event"));
        if !said("matcher").is_empty() {
            head.push_str(&format!(", matcher: {}", said("matcher")));
        }
        preview.parts.push(Part::Note(head));
    }
    let mut shown: Vec<String> = Vec::new();
    for option in &card.options {
        let Some(to) = Destination::from_option(&option.key) else {
            continue;
        };
        let place = match to {
            Destination::Project => "This project",
            Destination::All => "All projects",
        };
        let plan = user_dir
            .ok_or_else(|| "the home folder is unknown".to_owned())
            .and_then(|dir| proposals::plan(card, to, name, dir).map_err(|e| e.to_string()));
        let plan = match plan {
            Ok(plan) => plan,
            Err(e) => {
                let why = format!("{place}: cannot be saved: {e}");
                preview.parts.push(Part::Note(why));
                continue;
            }
        };
        if let (Some(command), Some(settings)) = (&plan.command, &plan.settings) {
            let head = format!("{place}: adds this hook to {}", settings.path.display());
            preview.parts.push(Part::Note(head));
            preview.parts.push(Part::Command(command.clone()));
        }
        for (path, content) in &plan.files {
            let head = format!("{place}: writes {}", path.display());
            if shown.contains(content) {
                let same = format!("{head}, with the same text as above");
                preview.parts.push(Part::Note(same));
            } else {
                preview.parts.push(Part::Note(head));
                preview.parts.push(Part::Text(content.clone()));
                shown.push(content.clone());
            }
        }
        for path in &plan.taken {
            preview.rename = true;
            let head = format!(
                "{place}: already there, so nothing is saved over it: {}",
                path.display()
            );
            preview.parts.push(Part::Note(head));
            if path.is_file() {
                let old = std::fs::read(path).unwrap_or_default();
                let old = clean(&String::from_utf8_lossy(&old), TAKEN_CHARS);
                preview.parts.push(Part::Text(old));
            }
        }
        if plan.taken.is_empty() {
            preview.save.push(option.key.clone());
        }
    }
}

/// Whether all of `end`'s height is inside what is drawn.
fn on_screen(end: Bounds<Pixels>, mask: Bounds<Pixels>) -> bool {
    let slack = px(0.5);
    end.top() >= mask.top() - slack
        && end.bottom() <= mask.bottom() + slack
        && end.left() < mask.right()
        && end.right() > mask.left()
}

/// The sightings, the box with the draft, the name box when the name is taken, and what a saved
/// card can take back.
pub(super) fn render_proposal<V: 'static>(
    card: &str,
    p: &ProposalView,
    scroll: Option<&ScrollHandle>,
    name: Option<&Entity<InputState>>,
    theme: &Theme,
    cx: &mut Context<V>,
    on: CardHandler<V>,
) -> Div {
    let caption = |id: ElementId, line: String| {
        div()
            .flex_none()
            .w_full()
            .min_w_0()
            .text_size(text::CAPTION)
            .text_color(theme.muted_foreground)
            .child(selectable::text(id, line))
    };
    let mut out = div().flex().flex_col().gap(space::XS).w_full().min_w_0();
    for (n, line) in p.sightings.iter().enumerate() {
        out = out.child(caption(("draft-seen", n).into(), line.clone()));
    }
    for (n, path) in p.saved.iter().enumerate() {
        out = out.child(caption(("draft-saved", n).into(), format!("Saved: {path}")));
    }
    if p.undone {
        out = out.child(caption("draft-undone".into(), "Taken back.".to_owned()));
    }
    if p.undo {
        let id = card.to_owned();
        let undo = Button::new(SharedString::from(format!("card-undo-{card}")))
            .xsmall()
            .h(HIT_TARGET)
            .ghost()
            .label("Undo")
            .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                on(this, CardCmd::Undo(id.clone()), w, cx);
            }));
        out = out.child(div().flex().child(undo));
    }
    if !p.open {
        return out;
    }
    let (Some(preview), Some(scroll)) = (&p.preview, scroll) else {
        let reading = "Reading the draft\u{2026}".to_owned();
        return out.child(caption("draft-reading".into(), reading));
    };

    let mut content = div()
        .id(SharedString::from(format!("card-draft-{card}")))
        .flex()
        .flex_col()
        .gap(space::XS)
        .w_full()
        .min_w_0()
        .max_h(BOX_HEIGHT)
        .overflow_y_scroll()
        .track_scroll(scroll);
    for (n, part) in preview.parts.iter().enumerate() {
        let code = |body: &str| {
            div()
                .flex_none()
                .w_full()
                .min_w_0()
                .p(space::SM)
                .rounded(radius::SM)
                .bg(theme.muted)
                .font_family(theme.mono_font_family.clone())
                .text_size(text::SMALL)
                .child(selectable::text(
                    ("draft-text", n),
                    body.replace('\t', "    "),
                ))
        };
        content = content.child(match part {
            Part::Note(line) => caption(("draft-note", n).into(), line.clone()),
            Part::Text(body) => code(body),
            Part::Command(command) => div()
                .flex_none()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(space::XS)
                .text_color(theme.warning)
                .child(
                    div()
                        .text_size(text::CAPTION)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child("Runs by itself"),
                )
                .child(code(command).border_1().border_color(theme.warning)),
        });
    }
    let (id, fingerprint, seen) = (card.to_owned(), preview.fingerprint, p.seen);
    let view = cx.entity();
    let end = canvas(
        |_, _, _| {},
        move |bounds, (), window, cx| {
            if !seen && on_screen(bounds, window.content_mask().bounds) {
                window.defer(cx, move |w, cx| {
                    view.update(cx, |this, cx| {
                        on(this, CardCmd::Seen { id, fingerprint }, w, cx);
                    });
                });
            }
        },
    )
    .flex_none()
    .w_full()
    .h(px(1.0));
    content = content.child(end);

    let scrolls = scroll.max_offset().y > px(0.0);
    out = out.child(
        div()
            .w_full()
            .min_w_0()
            .when(scrolls, |d| d.on_scroll(|_, _, cx| cx.stop_propagation()))
            .child(content),
    );
    if !preview.save.is_empty() && !p.seen {
        let hint = "Scroll to the end to save.".to_owned();
        out = out.child(caption("draft-hint".into(), hint));
    }
    if preview.rename
        && let Some(input) = name
    {
        out = out
            .child(caption(
                "draft-rename".into(),
                "Save it under another name:".to_owned(),
            ))
            .child(Input::new(input).small());
    }
    out
}
