use std::collections::HashSet;

use gpui::{App, Context, Point, Window, prelude::*, px};
use gpui_component::input::{InputEvent, InputState};
use kiln_core::cards::{Card, CardStore};
use kiln_core::proposals;
use kiln_core::scripts::card as script;

use super::{CardCmd, CardsPanel, UserConfig, proposal};

#[derive(Default)]
pub(super) struct State {
    pub(super) reading: HashSet<String>,
}

impl CardsPanel {
    /// Starts reading the text of an open Script card that is not here yet.
    pub(super) fn read_script(&mut self, card: &Card, cx: &mut Context<Self>) {
        if !card.is_open()
            || !script::is_script(card)
            || proposals::is_proposed(card)
            || self.scripts.contains_key(&card.id)
            || !self.drafts.reading.insert(card.id.clone())
        {
            return;
        }
        let dirs = self.area.read(cx).dirs().clone();
        let card = card.clone();
        cx.spawn(async move |this, cx| {
            let id = card.id.clone();
            let read = cx
                .background_executor()
                .spawn(async move { script::steps_of(&dirs, &card).map_err(|e| e.to_string()) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.drafts.reading.remove(&id);
                this.scripts.insert(id, read);
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether card `id` stays listed although it is resolved.
    #[cfg(test)]
    pub(crate) fn kept(&self, id: &str) -> bool {
        self.state.answered.contains(id)
    }

    /// The fingerprint of what proposal `id` shows, and whether its end was on screen.
    #[cfg(test)]
    pub(crate) fn draft_state(&self, id: &str) -> Option<(u64, bool)> {
        let (_, preview) = self.previews.get(id)?;
        let seen = self.seen.get(id) == Some(&preview.fingerprint);
        Some((preview.fingerprint, seen))
    }

    /// The name typed for a proposal whose name is taken.
    pub(super) fn typed_name(&self, id: &str, cx: &App) -> Option<String> {
        let (input, _) = self.names.get(id)?;
        let typed = input.read(cx).value().trim().to_owned();
        (!typed.is_empty()).then_some(typed)
    }

    /// Starts reading what an open proposal card would save, when that is not here or is old.
    pub(super) fn read_proposal(
        &mut self,
        card: &Card,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !card.is_open() || !proposals::is_proposed(card) {
            return;
        }
        let id = card.id.clone();
        self.scrolls.entry(id.clone()).or_default();
        let preview = self.previews.get(&id);
        if preview.is_some_and(|(_, p)| p.rename) && !self.names.contains_key(&id) {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("new-name"));
            let sub = cx.subscribe(&input, |_, _, _: &InputEvent, cx| cx.notify());
            self.names.insert(id.clone(), (input, sub));
        }
        let name = self.typed_name(&id, cx);
        let current = self
            .previews
            .get(&id)
            .is_some_and(|(meta, p)| *meta == card.meta && p.name == name);
        if current || !self.drafts.reading.insert(id.clone()) {
            return;
        }
        let dirs = self.area.read(cx).dirs().clone();
        let user_dir = match cx.try_global::<UserConfig>() {
            Some(set) => Some(set.0.clone()),
            None => proposals::user_config(&dirs, |k| std::env::var_os(k)),
        };
        let card = card.clone();
        cx.spawn(async move |this, cx| {
            let meta = card.meta.clone();
            let read = cx
                .background_executor()
                .spawn(async move {
                    let name = name.as_deref();
                    proposal::read_preview(&dirs, &card, name, user_dir.as_deref())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.drafts.reading.remove(&id);
                if let Some(scroll) = this.scrolls.get(&id)
                    && this
                        .previews
                        .get(&id)
                        .is_none_or(|(_, p)| p.fingerprint != read.fingerprint)
                {
                    scroll.set_offset(Point::default());
                }
                this.previews.insert(id, (meta, read));
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn scroll_draft(&mut self, id: &str, by: i32) {
        let Some(scroll) = self.scrolls.get(id) else {
            return;
        };
        let mut offset = scroll.offset();
        #[allow(clippy::cast_precision_loss)]
        let moved = offset.y - px(by as f32);
        offset.y = moved.max(-scroll.max_offset().y).min(px(0.0));
        scroll.set_offset(offset);
    }

    /// Saves once, and only what the card showed to its end.
    pub(super) fn save(
        &mut self,
        id: String,
        key: String,
        fingerprint: u64,
        cx: &mut Context<Self>,
    ) {
        let typed = self.typed_name(&id, cx);
        let Some((_, preview)) = self.previews.get(&id) else {
            return;
        };
        if preview.fingerprint != fingerprint
            || self.seen.get(&id) != Some(&fingerprint)
            || !preview.save.contains(&key)
            || preview.name != typed
            || !self.saving.insert(id.clone())
        {
            return;
        }
        let name = preview.name.clone();
        self.state.answered.insert(id.clone());
        let saved = self
            .area
            .update(cx, |a, acx| a.answer_card_option(&id, &key, name, acx));
        cx.spawn(async move |this, cx| {
            let saved = saved.recv_async().await == Ok(true);
            let _ = this.update(cx, |this, cx| {
                this.saving.remove(&id);
                this.previews.remove(&id);
                if saved {
                    this.pulses.fire("counts");
                } else {
                    this.state.answered.remove(&id);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn undo(&mut self, id: String, cx: &mut Context<Self>) {
        if !self.saving.insert(id.clone()) {
            return;
        }
        let dirs = self.area.read(cx).dirs().clone();
        cx.spawn(async move |this, cx| {
            let card = id.clone();
            let undone = cx
                .background_executor()
                .spawn(async move { proposals::undo(&CardStore::new(dirs.cards_file()), &card) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.saving.remove(&id);
                this.area.update(cx, |a, acx| match undone {
                    Ok(files) => a.set_notice(format!("Took back {} file(s).", files.len()), acx),
                    Err(e) => a.set_error(format!("Could not take it back: {e}"), acx),
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// At `let focus = match &cmd`: What answers a card leaves the keyboard on it; a card put away
    /// takes it with it.
    pub(crate) fn on_card(&mut self, cmd: CardCmd, window: &mut Window, cx: &mut Context<Self>) {
        let escape = matches!(cmd, CardCmd::Escape(_));
        let focus = match &cmd {
            CardCmd::Later(_) | CardCmd::ShowSession(_) => Some(self.focus.clone()),
            CardCmd::Widen(id) => self.card_focus.get(id).cloned(),
            _ => self
                .answer_of(&cmd, cx)
                .and_then(|(id, ..)| self.card_focus.get(&id).cloned()),
        };
        self.handle(cmd, cx);
        if let Some(focus) = focus {
            window.focus(&focus, cx);
        }
        if escape
            && !self.is_open(cx)
            && let Some(prior) = self.prior.take()
        {
            window.focus(&prior, cx);
        }
    }
}
