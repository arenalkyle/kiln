use gpui::{AnyElement, ClickEvent, Context, SharedString, div, prelude::*};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{ActiveTheme, IconName, Selectable, Sizable};

use super::CardsPanel;
use crate::cards_model::{CardFilter, PanelTarget};
use crate::motion::busy_after;
use crate::tokens::{HIT_TARGET, space, text};

impl CardsPanel {
    /// One tab per view with something in it, and always the one shown.
    pub(super) fn render_tabs(&self, sessions: bool, cx: &mut Context<Self>) -> AnyElement {
        let (needs, cards, tickets) = {
            let a = self.area.read(cx);
            (
                !a.needs_you().is_empty(),
                !a.cards().is_empty(),
                !a.tickets_awaiting().is_empty(),
            )
        };
        let retro = {
            let a = self.area.read(cx);
            a.settings().is_some_and(|s| s.retro.on)
                || a.workspace()
                    .is_some_and(|ws| ws.root().join(".kiln").join("retro").is_dir())
        };
        let inbox = !self.area.read(cx).inbox().is_empty();
        let tabs = [
            ("Sessions", PanelTarget::Sessions, sessions),
            ("Retro", PanelTarget::Retro, retro),
            ("Needs you", PanelTarget::NeedsYou, needs),
            ("Cards", PanelTarget::Cards(CardFilter::All), cards),
            ("Tickets", PanelTarget::Tickets, tickets),
            ("Inbox", PanelTarget::Inbox, inbox),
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
        row = row.child(div().flex_1()).child(
            Button::new("panel-close")
                .small()
                .h(HIT_TARGET)
                .ghost()
                .icon(IconName::Close)
                .tooltip("Close")
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.dismiss(window, cx))),
        );
        row.into_any_element()
    }
}
