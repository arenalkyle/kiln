//! The quiet usage line of a Session or a Ticket (ADR-0018), and what it grows into. The
//! numbers are read by the poll ([`crate::terminal_area`]), and only for what is on screen.

use std::collections::HashMap;

use gpui::{App, ClickEvent, SharedString, Window, div, prelude::*};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{ActiveTheme as _, Sizable as _};
use kiln_core::ticket_usage::TicketTotal;
use kiln_core::usage::{Tokens, format_tokens};

use crate::motion::expand;
use crate::status_bar_model::short_model;
use crate::tokens::{HIT_TARGET, space, text};

/// Whose tokens a line shows.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Subject {
    Session(String),
    Ticket(String),
}

/// What the last poll read for the lines on screen. A subject that is not in it has not been
/// read yet, and has no line. A Session is a total of one Session.
pub type Usage = HashMap<Subject, TicketTotal>;

/// "1.2M tokens · 3 Sessions"; what is not known is said, never written as 0.
pub fn wording(subject: &Subject, total: &TicketTotal) -> String {
    if total.sessions <= total.unrecorded {
        return "not recorded".to_owned();
    }
    let tokens = format!("{} tokens", format_tokens(total.total().total()));
    let n = total.sessions;
    let s = if n == 1 { "" } else { "s" };
    match subject {
        Subject::Session(_) => tokens,
        Subject::Ticket(_) if total.unrecorded > 0 => format!(
            "{tokens} \u{b7} {} of {n} Session{s} not recorded",
            total.unrecorded
        ),
        Subject::Ticket(_) => format!("{tokens} \u{b7} {n} Session{s}"),
    }
}

/// The four counts, named.
fn counts(t: &Tokens) -> [String; 4] {
    [
        format!("input {}", format_tokens(t.input)),
        format!("output {}", format_tokens(t.output)),
        format!("cache write {}", format_tokens(t.cache_creation)),
        format!("cache read {}", format_tokens(t.cache_read)),
    ]
}

/// What the grown line reads: the four counts, then each model with its own.
pub fn details(total: &TicketTotal) -> (Vec<String>, Vec<(String, String)>) {
    let models = total
        .models
        .iter()
        .map(|(model, t)| (short_model(model), counts(t).join(" \u{b7} ")))
        .collect();
    (counts(&total.total()).to_vec(), models)
}

/// The line, and under it what a click grows it into. `prefix` names the Ticket where the line
/// could be taken for something else. With nothing to grow it is plain text.
///
/// At `let line = …`: A label never wraps, and the narrowest sidebar is narrower than the longest
/// line: the words are a child that does, and the button grows with them.
#[allow(clippy::too_many_arguments)]
pub fn usage_line(
    id: &str,
    subject: &Subject,
    total: &TicketTotal,
    prefix: Option<&str>,
    open: bool,
    toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> gpui::Div {
    let muted = cx.theme().muted_foreground;
    let words = wording(subject, total);
    let words = match prefix {
        Some(p) => format!("{p} \u{b7} {words}"),
        None => words,
    };
    let root = div()
        .flex()
        .flex_none()
        .flex_col()
        .text_size(text::CAPTION)
        .text_color(muted);
    if total.models.is_empty() {
        return root.child(SharedString::from(words));
    }
    let (all, models) = details(total);
    let body = div()
        .flex()
        .flex_col()
        .gap(space::XS)
        .pl(space::SM)
        .children(all.into_iter().map(|line| div().child(line)))
        .children(models.into_iter().map(|(model, line)| {
            div()
                .flex()
                .flex_col()
                .child(div().text_color(cx.theme().foreground).child(model))
                .child(div().child(line))
        }));
    let line = Button::new(SharedString::from(id.to_owned()))
        .ghost()
        .xsmall()
        .w_full()
        .h_auto()
        .min_h(HIT_TARGET)
        .text_color(muted)
        .accessibility_label(words.clone())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .child(SharedString::from(words)),
        )
        .on_click(toggle);
    root.child(line).child(expand(
        SharedString::from(format!("{id}-grown")),
        open,
        body,
        window,
        cx,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn total(sessions: usize, unrecorded: usize, input: u64) -> TicketTotal {
        let mut t = TicketTotal {
            sessions,
            unrecorded,
            ..TicketTotal::default()
        };
        if sessions > unrecorded {
            let tokens = Tokens {
                input,
                output: 2_000,
                cache_creation: 3_000,
                cache_read: 4_000,
            };
            t.models.insert("claude-opus-5-6".into(), tokens);
        }
        t
    }

    #[test]
    fn the_line_for_each_case() {
        let ticket = Subject::Ticket("TIX-1".into());
        let session = Subject::Session("s".into());
        let of = |subject: &Subject, t: TicketTotal| wording(subject, &t);
        assert_eq!(
            of(&ticket, total(3, 0, 1_191_000)),
            "1.2M tokens \u{b7} 3 Sessions"
        );
        assert_eq!(
            of(&ticket, total(1, 0, 1_000)),
            "10k tokens \u{b7} 1 Session"
        );
        assert_eq!(
            of(&ticket, total(5, 2, 1_191_000)),
            "1.2M tokens \u{b7} 2 of 5 Sessions not recorded"
        );
        assert_eq!(of(&ticket, total(2, 2, 0)), "not recorded");
        assert_eq!(of(&ticket, total(0, 0, 0)), "not recorded");
        assert_eq!(of(&session, total(1, 0, 1_000)), "10k tokens");
        assert_eq!(of(&session, total(1, 1, 0)), "not recorded");
    }

    #[test]
    fn open_it_names_the_four_counts_and_then_each_model() {
        let (all, models) = details(&total(1, 0, 1_000));
        assert_eq!(
            all,
            ["input 1k", "output 2k", "cache write 3k", "cache read 4k"]
        );
        assert_eq!(
            models,
            [(
                "Opus 5.6".to_owned(),
                "input 1k \u{b7} output 2k \u{b7} cache write 3k \u{b7} cache read 4k".to_owned()
            )]
        );
    }
}
