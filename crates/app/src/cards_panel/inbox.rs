//! The Inbox view: the unseen warnings, errors and limits, newest first, in full.

use gpui::{
    AnyElement, ClickEvent, Context, Entity, SharedString, Subscription, Window, div, prelude::*,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{Sizable, Theme};
use kiln_core::inbox::EntryKind;

use super::list::scrolling;
use super::{CardsPanel, quiet};
use crate::hide_form::{HideEvent, HideForm};
use crate::tokens::{HIT_TARGET, space, text};

/// The open "Don't show this again" menu, with the ID of its row.
pub(super) struct Hiding {
    id: String,
    pub(super) form: Entity<HideForm>,
    _sub: Subscription,
}

impl CardsPanel {
    #[cfg(test)]
    pub fn hide_menu(&self) -> Option<Entity<HideForm>> {
        self.hiding.as_ref().map(|h| h.form.clone())
    }

    pub(crate) fn open_hide_menu(
        &mut self,
        id: String,
        words: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let form = cx.new(|cx| HideForm::new(words, window, cx));
        let sub = cx.subscribe(&form, |panel, _, ev: &HideEvent, cx| {
            panel.hiding = None;
            if let HideEvent::Hide(choice) = ev {
                let choice = choice.clone();
                panel.area.update(cx, |a, acx| a.hide_warnings(choice, acx));
            }
            cx.notify();
        });
        self.hiding = Some(Hiding {
            id,
            form,
            _sub: sub,
        });
        cx.notify();
    }

    pub(super) fn render_inbox(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let area = self.area.read(cx);
        let entries: Vec<_> = area
            .inbox()
            .iter()
            .rev()
            .map(|e| {
                let from = e
                    .session
                    .as_deref()
                    .map(|s| format!("Session {}", area.session_name(s)));
                let words = (e.kind == EntryKind::Warning).then(|| e.words.clone());
                (e.id.clone(), e.kind, e.text.clone(), from, words)
            })
            .collect();
        if entries.is_empty() {
            return scrolling(vec![quiet("Nothing unseen.", theme)]).into_any_element();
        }
        let rows = entries
            .into_iter()
            .map(|(id, kind, words, from, command)| {
                let color = match kind {
                    EntryKind::Error => theme.danger,
                    EntryKind::Warning | EntryKind::Limit => theme.warning,
                };
                let form = self
                    .hiding
                    .as_ref()
                    .filter(|h| h.id == id)
                    .map(|h| h.form.clone());
                let menu = command.map(|command| {
                    let id = id.clone();
                    Button::new(SharedString::from(format!("inbox-menu-{id}")))
                        .ghost()
                        .small()
                        .h(HIT_TARGET)
                        .w(HIT_TARGET)
                        .label("\u{22ef}")
                        .tooltip("Don't show this again\u{2026}")
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.open_hide_menu(id.clone(), &command, window, cx);
                        }))
                });
                let row = div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(space::SM)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .text_size(text::SMALL)
                            .children(
                                from.map(|f| div().text_color(theme.muted_foreground).child(f)),
                            )
                            .child(div().text_color(color).child(words)),
                    )
                    .children(menu)
                    .child(
                        Button::new(SharedString::from(format!("inbox-seen-{id}")))
                            .small()
                            .h(HIT_TARGET)
                            .label("Seen")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.area.update(cx, |a, acx| a.mark_seen(&id, acx));
                            })),
                    );
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(space::XS)
                    .child(row)
                    .children(form)
                    .into_any_element()
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(space::SM)
            .child(
                div().flex().justify_end().child(
                    Button::new("inbox-seen-all")
                        .small()
                        .h(HIT_TARGET)
                        .ghost()
                        .label("Mark all seen")
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.area.update(cx, |a, acx| a.mark_all_seen(acx));
                        })),
                ),
            )
            .child(scrolling(rows))
            .into_any_element()
    }
}
