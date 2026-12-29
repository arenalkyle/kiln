use std::collections::HashSet;
use std::path::Path;

use gpui::{ClipboardItem, Context};
use kiln_core::result_page;
use kiln_core::time::OffsetDateTime;

use super::{CardsPanel, copy};
use crate::cards_model::card_view;

#[derive(Default)]
pub(super) struct State {
    pub(super) paging: HashSet<String>,
}

impl CardsPanel {
    pub(super) fn open_mock(&self, path: &Path, cx: &mut Context<Self>) {
        if let Err(e) = crate::webview::open_mock(path) {
            self.area.update(cx, |a, acx| {
                a.set_error(format!("Could not open the mock-up: {e}"), acx);
            });
        }
    }

    /// Puts the card's text on the clipboard and pulses the card.
    pub(super) fn copy_text(&mut self, id: &str, cx: &mut Context<Self>) {
        let listed = self.listed(cx);
        let now = OffsetDateTime::now_utc();
        let area = self.area.read(cx);
        let Some(card) = area.cards().iter().find(|c| c.id == id) else {
            return;
        };
        let mut view = self.view_of(card, now, &listed, cx);
        // What "Show full" would uncover is part of the card.
        if view.expandable {
            view.body = card_view(card, true, now).body;
        }
        let text = copy::card_text(&view);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.pulses.fire(format!("card-{id}"));
        cx.notify();
    }

    pub(super) fn save_page(&mut self, id: String, cx: &mut Context<Self>) {
        let area = self.area.read(cx);
        let card = area.cards().iter().find(|c| c.id == id).cloned();
        let (Some(card), Some(ws)) = (card, area.workspace().cloned()) else {
            return;
        };
        if !self.export.paging.insert(id.clone()) {
            return;
        }
        let name = result_page::page_name(&card);
        let chosen = cx.prompt_for_new_path(ws.root(), Some(&name));
        cx.spawn(async move |this, cx| {
            let saved = match chosen.await {
                Ok(Ok(Some(path))) => cx
                    .background_executor()
                    .spawn(async move { result_page::save_page(&card, &ws, &path) })
                    .await
                    .map(|()| true)
                    .map_err(|e| e.to_string()),
                Ok(Err(e)) => Err(format!("{e:#}")),
                _ => Ok(false),
            };
            let _ = this.update(cx, |this, cx| {
                this.export.paging.remove(&id);
                match saved {
                    Ok(true) => this.pulses.fire(format!("card-{id}")),
                    Ok(false) => {}
                    Err(why) => this.area.update(cx, |a, acx| {
                        a.set_error(format!("Could not save the page: {why}"), acx);
                    }),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
