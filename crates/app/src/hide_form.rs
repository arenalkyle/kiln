//! "Don't show this again" on a warning: the menu of a pop-up or of an inbox row. For a command
//! warning it holds the pattern, to be edited before it is saved.

use gpui::{
    Context, Entity, EventEmitter, FocusHandle, IntoElement, KeyDownEvent, Render, Subscription,
    Window, div, prelude::*, px,
};
use gpui_component::ActiveTheme;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Escape, Input, InputEvent, InputState};
use kiln_core::patterns::{self, HiddenWarnings};

use crate::popups::WIDTH;
use crate::tokens::{HIT_TARGET, radius, space, text};
use crate::ui::error_text;

/// What is not to be shown again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hide {
    Pattern(String),
    /// The same-file warning, for all files.
    SameFile,
}

impl Hide {
    pub fn add_to(&self, hidden: &mut HiddenWarnings) {
        match self {
            Self::Pattern(p) if !hidden.patterns.contains(p) => hidden.patterns.push(p.clone()),
            Self::Pattern(_) => {}
            Self::SameFile => hidden.same_file = true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HideEvent {
    Hide(Hide),
    Cancel,
}

pub struct HideForm {
    /// `None` for the same-file warning, which has no command.
    pattern: Option<Entity<InputState>>,
    /// The warning is about a command after a pipe or under `xargs`.
    piped: bool,
    error: Option<&'static str>,
    focus: FocusHandle,
    _sub: Option<Subscription>,
}

impl EventEmitter<HideEvent> for HideForm {}

impl HideForm {
    /// The form for the warning with these words, with the keyboard in it.
    pub fn new(words: &[String], window: &mut Window, cx: &mut Context<Self>) -> Self {
        let pattern = (!words.is_empty()).then(|| {
            let proposed = patterns::propose(words);
            cx.new(|cx| InputState::new(window, cx).default_value(proposed))
        });
        let focus = cx.focus_handle();
        let sub = pattern.as_ref().map(|input| {
            input.update(cx, |input, cx| input.focus(window, cx));
            cx.subscribe(input, |form, _, ev: &InputEvent, cx| match ev {
                InputEvent::PressEnter { .. } => form.submit(cx),
                InputEvent::Change => {
                    form.error = None;
                    cx.notify();
                }
                _ => {}
            })
        });
        if pattern.is_none() {
            window.focus(&focus, cx);
        }
        Self {
            pattern,
            piped: patterns::is_piped(words),
            error: None,
            focus,
            _sub: sub,
        }
    }

    #[cfg(test)]
    pub fn pattern(&self) -> Option<Entity<InputState>> {
        self.pattern.clone()
    }

    #[cfg(test)]
    pub fn error(&self) -> Option<&'static str> {
        self.error
    }

    /// Saves what the form says, or says why it cannot.
    pub fn submit(&mut self, cx: &mut Context<Self>) {
        let choice = match &self.pattern {
            None => Hide::SameFile,
            Some(input) => match patterns::check(&input.read(cx).value()) {
                Ok(pattern) => Hide::Pattern(pattern.to_owned()),
                Err(why) => {
                    self.error = Some(why);
                    cx.notify();
                    return;
                }
            },
        };
        cx.emit(HideEvent::Hide(choice));
    }
}

impl Render for HideForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let says = match self.pattern {
            Some(_) if self.piped => "Hides only this whole command, also in a shared checkout.",
            Some(_) => "Hides matching commands, also in a shared checkout. * is any words.",
            None => "Hides this warning for all files. Settings lists it.",
        };
        div()
            .debug_selector(|| "hide-form".to_owned())
            .track_focus(&self.focus)
            .w(px(WIDTH))
            .flex()
            .flex_col()
            .gap(space::XS)
            .p(space::SM)
            .rounded(radius::LG)
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .text_size(text::CAPTION)
            .occlude()
            .capture_action(cx.listener(|_, _: &Escape, _, cx| {
                cx.stop_propagation();
                cx.emit(HideEvent::Cancel);
            }))
            .on_key_down(cx.listener(|_, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(HideEvent::Cancel);
                }
            }))
            .children(self.pattern.as_ref().map(Input::new))
            .child(div().text_color(theme.muted_foreground).child(says))
            .children(self.error.map(|why| error_text(why, cx)))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(space::SM)
                    .child(
                        Button::new("hide-cancel")
                            .ghost()
                            .h(HIT_TARGET)
                            .label("Cancel")
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.stop_propagation();
                                cx.emit(HideEvent::Cancel);
                            })),
                    )
                    .child(
                        Button::new("hide-save")
                            .primary()
                            .h(HIT_TARGET)
                            .label("Don't show this again")
                            .on_click(cx.listener(|form, _, _, cx| {
                                cx.stop_propagation();
                                form.submit(cx);
                            })),
                    ),
            )
    }
}
