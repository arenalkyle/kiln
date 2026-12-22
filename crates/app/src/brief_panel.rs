//! The Catch-up brief (10.2): a popover under the header's "Catch up" button with at most seven
//! cards, one per theme. Facts are read off the UI thread and shown first; the `claude -p`
//! summaries fill in when they arrive. Nothing counts as seen until "Mark as seen". "End of day"
//! is the last 24 hours as a wrap-up and never moves that mark. Esc closes.

use std::collections::HashSet;

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, IntoElement, KeyBinding, Render,
    SharedString, Window, actions, div, prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::scroll::ScrollableElement;
use gpui_component::{ActiveTheme, Disableable, Selectable, Sizable, Theme};
use kiln_core::catchup::summary::{self, Variant};
use kiln_core::catchup::{
    BriefCard, Category, Fact, end_of_day_since, gather_with, last_viewed, mark_viewed,
};
use kiln_core::index::Index;
use kiln_core::time::OffsetDateTime;
use kiln_core::{Dirs, Settings, Workspace};

use crate::motion::{busy_after, expand, pulse, staged};
use crate::terminal_area::TerminalArea;
use crate::tokens::{HIT_TARGET, radius, space, text};
use crate::ui::Pulses;

actions!(kiln_brief, [CloseBrief]);

/// Facts a card shows before "Show all".
const FACTS_SHOWN: usize = 3;

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", CloseBrief, Some("KilnBrief"))]);
}

/// One read of the facts.
struct Loaded {
    /// From before the read: what "Mark as seen" records.
    at: OffsetDateTime,
    since: OffsetDateTime,
    cards: Vec<BriefCard>,
    /// What the summaries are cached under; `None` when they are off or there is nothing.
    key: Option<String>,
}

fn load(
    ws: &Workspace,
    dirs: &Dirs,
    settings: &Settings,
    variant: Variant,
) -> kiln_core::Result<Loaded> {
    let at = OffsetDateTime::now_utc();
    let mut index = Index::open(ws, dirs)?;
    index.sync()?;
    index.sync_sessions(dirs, &settings.external_prefixes)?;
    let since = match variant {
        Variant::SinceViewed => last_viewed(dirs, ws),
        Variant::EndOfDay => Some(end_of_day_since(at)),
    };
    let brief = gather_with(&index, dirs, since, at, settings.tickets_enabled)?;
    let cards = brief.cards();
    let key = (!cards.is_empty() && summary::command(settings).is_some())
        .then(|| summary::prompt(&cards, variant));
    Ok(Loaded {
        at,
        since: brief.since,
        cards,
        key,
    })
}

fn counts_line(cards: &[BriefCard]) -> String {
    let count = |c: Category| {
        cards
            .iter()
            .flat_map(|card| &card.facts)
            .filter(|f| f.kind.category() == c)
            .count()
    };
    let decisions = count(Category::Decision);
    let failures = count(Category::Failure);
    format!(
        "{decisions} to decide, {failures} failed, {} done, {} other",
        count(Category::Done),
        count(Category::Info)
    )
}

fn category_color(c: Category, theme: &Theme) -> gpui::Hsla {
    match c {
        Category::Decision => theme.warning,
        Category::Failure => theme.danger,
        Category::Done => theme.success,
        Category::Info => theme.muted_foreground,
    }
}

pub struct BriefPanel {
    area: Entity<TerminalArea>,
    focus: FocusHandle,
    /// What had focus before the brief opened; it gets it back.
    prior: Option<FocusHandle>,
    open: bool,
    variant: Variant,
    /// Bumped by every read; an older read's result is dropped.
    generation: u64,
    loaded: Option<Result<Loaded, String>>,
    /// Summaries already written, by prompt, so reopening does not ask again.
    summaries: Option<(String, Vec<Option<String>>)>,
    pending: HashSet<String>,
    failed: Option<(String, String)>,
    seen: bool,
    /// Cards showing all their facts.
    all: HashSet<usize>,
    /// Facts showing their details, by card and row.
    details: HashSet<(usize, usize)>,
    pulses: Pulses,
}

impl BriefPanel {
    pub fn new(area: Entity<TerminalArea>, cx: &mut Context<Self>) -> Self {
        Self {
            area,
            focus: cx.focus_handle(),
            prior: None,
            open: false,
            variant: Variant::SinceViewed,
            generation: 0,
            loaded: None,
            summaries: None,
            pending: HashSet::new(),
            failed: None,
            seen: false,
            all: HashSet::new(),
            details: HashSet::new(),
            pulses: Pulses::default(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            self.dismiss(window, cx);
        } else {
            self.prior = window.focused(cx);
            self.open = true;
            window.focus(&self.focus, cx);
            self.refresh(cx);
        }
    }

    /// Closes on the user's own request (Esc, the button): focus goes back where it was.
    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(prior) = self.prior.take() {
            window.focus(&prior, cx);
        }
        self.close(cx);
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        cx.notify();
    }

    fn set_variant(&mut self, variant: Variant, cx: &mut Context<Self>) {
        if self.variant != variant {
            self.variant = variant;
            self.refresh(cx);
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.loaded = None;
        self.failed = None;
        self.seen = false;
        self.all.clear();
        self.details.clear();
        cx.notify();
        let Some((ws, settings, dirs)) = self.area.read(cx).brief_context() else {
            return;
        };
        let (generation, variant) = (self.generation, self.variant);
        let read = {
            let settings = settings.clone();
            let dirs = dirs.clone();
            cx.background_spawn(async move {
                load(&ws, &dirs, &settings, variant).map_err(|e| e.to_string())
            })
        };
        cx.spawn(async move |this, cx| {
            let loaded = read.await;
            // The window may be gone by now.
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                if let Ok(l) = &loaded {
                    this.summarize(l, settings, dirs, cx);
                }
                this.loaded = Some(loaded);
                cx.notify();
            });
        })
        .detach();
    }

    fn summarize(&mut self, l: &Loaded, settings: Settings, dirs: Dirs, cx: &mut Context<Self>) {
        let Some(key) = l.key.clone() else { return };
        let cached = self.summaries.as_ref().is_some_and(|(k, _)| *k == key);
        if cached || !self.pending.insert(key.clone()) {
            return;
        }
        let (cards, variant) = (l.cards.clone(), self.variant);
        let asked = cx.background_spawn(async move {
            summary::summarize(&settings, &dirs, &cards, variant).map_err(|e| e.to_string())
        });
        cx.spawn(async move |this, cx| {
            let answer = asked.await;
            let _ = this.update(cx, |this, cx| {
                this.pending.remove(&key);
                match answer {
                    Ok(s) => this.summaries = Some((key, s)),
                    Err(e) => this.failed = Some((key, e)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn mark_seen(&mut self, cx: &mut Context<Self>) {
        let Some(Ok(l)) = &self.loaded else { return };
        let Some((ws, _, dirs)) = self.area.read(cx).brief_context() else {
            return;
        };
        match mark_viewed(&dirs, &ws, l.at) {
            Ok(_) => {
                self.seen = true;
                self.pulses.fire("seen");
            }
            Err(e) => {
                let message = format!("Could not mark the brief as seen: {e}");
                self.area.update(cx, |a, acx| a.set_notice(message, acx));
            }
        }
        cx.notify();
    }

    /// Goes to the card or Ticket a fact is about.
    fn open_fact(&mut self, card: Option<String>, ticket: Option<String>, cx: &mut Context<Self>) {
        self.area.update(cx, |a, acx| {
            let known = card.filter(|id| a.cards().iter().any(|c| c.id == *id));
            match (known, ticket) {
                (Some(id), _) => a.open_card(&id, acx),
                (None, Some(t)) => a.open_ticket(&t, acx),
                (None, None) => {}
            }
        });
        self.close(cx);
    }

    fn render_fact(
        &self,
        at: (usize, usize),
        f: &Fact,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let has_more = f.detail.is_some() || f.files_total > 0;
        let goes = f.card.is_some() || f.ticket.is_some();
        let name = |what: &str| SharedString::from(format!("brief-{what}-{}-{}", at.0, at.1));
        let row = div()
            .id(name("fact"))
            .flex()
            .items_center()
            .gap(space::SM)
            .min_h(HIT_TARGET)
            .px(space::XS)
            .rounded(radius::SM)
            .text_size(text::SMALL)
            .child(
                div()
                    .flex_none()
                    .w(px(56.0))
                    .text_size(text::CAPTION)
                    .text_color(category_color(f.kind.category(), theme))
                    .child(f.kind.category().as_str()),
            )
            .child(div().flex_1().min_w_0().child(f.title.clone()))
            .when(has_more || goes, |d| {
                d.cursor_pointer()
                    .hover(|s| s.bg(theme.muted))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if !this.details.remove(&at) {
                            this.details.insert(at);
                        }
                        cx.notify();
                    }))
            });
        let mut more = div()
            .flex()
            .flex_col()
            .items_start()
            .gap(space::XS)
            .pl(px(64.0))
            .pb(space::XS)
            .text_size(text::SMALL)
            .text_color(theme.muted_foreground);
        if let Some(d) = &f.detail {
            more = more.child(d.clone());
        }
        if f.files_total > 0 {
            more = more.child(format!(
                "{} file{} (+{} -{}): {}",
                f.files_total,
                if f.files_total == 1 { "" } else { "s" },
                f.added,
                f.removed,
                f.files.join(", ")
            ));
        }
        if goes {
            let (card, ticket) = (f.card.clone(), f.ticket.clone());
            more = more.child(
                Button::new(name("open"))
                    .xsmall()
                    .ghost()
                    .label("Open")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.open_fact(card.clone(), ticket.clone(), cx);
                    })),
            );
        }
        let open = self.details.contains(&at);
        div()
            .flex()
            .flex_col()
            .child(row)
            .child(expand(name("more"), open, more, window, cx))
            .into_any_element()
    }

    fn render_cards(
        &self,
        l: &Loaded,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let summaries = self
            .summaries
            .as_ref()
            .filter(|(k, _)| l.key.as_ref() == Some(k));
        let waiting = l.key.as_ref().is_some_and(|k| self.pending.contains(k));
        let mut out = Vec::new();
        for (n, c) in l.cards.iter().enumerate() {
            let mut card = div()
                .flex()
                .flex_col()
                .gap(space::XS)
                .p(space::MD)
                .rounded(radius::LG)
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .child(
                    div()
                        .text_size(text::BODY)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(c.title.clone()),
                );
            if !c.tickets.is_empty() {
                card = card.child(
                    div()
                        .text_size(text::CAPTION)
                        .text_color(theme.muted_foreground)
                        .child(c.tickets.join(", ")),
                );
            }
            if let Some(s) = summaries.and_then(|(_, s)| s.get(n).cloned().flatten()) {
                card = card.child(div().text_size(text::SMALL).child(s));
            } else if waiting {
                card = card.child(busy_after(
                    div()
                        .text_size(text::SMALL)
                        .text_color(theme.muted_foreground)
                        .child("Summarising\u{2026}"),
                    SharedString::from(format!("brief-busy-{n}")),
                ));
            }
            let shown = if self.all.contains(&n) {
                c.facts.len()
            } else {
                c.facts.len().min(FACTS_SHOWN)
            };
            for (row, f) in c.facts.iter().take(shown).enumerate() {
                card = card.child(self.render_fact((n, row), f, theme, window, cx));
            }
            if c.facts.len() > FACTS_SHOWN {
                let label = if self.all.contains(&n) {
                    "Show less".to_owned()
                } else {
                    format!("Show all {}", c.facts.len())
                };
                card = card.child(
                    div().child(
                        Button::new(SharedString::from(format!("brief-all-{n}")))
                            .xsmall()
                            .ghost()
                            .label(label)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if !this.all.remove(&n) {
                                    this.all.insert(n);
                                }
                                cx.notify();
                            })),
                    ),
                );
            }
            // The first card leads.
            out.push(
                staged(
                    div().flex_none().child(card),
                    SharedString::from(format!("brief-stage-{}-{n}", self.generation)),
                    u32::try_from(n).unwrap_or(0).min(4),
                )
                .into_any_element(),
            );
        }
        out
    }
}

impl Render for BriefPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let variant_button = |label: &'static str, v: Variant, cx: &mut Context<Self>| {
            Button::new(label)
                .small()
                .ghost()
                .label(label)
                .selected(self.variant == v)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_variant(v, cx)))
        };
        let mut header = div()
            .flex()
            .items_center()
            .gap(space::XS)
            .child(variant_button("Since last look", Variant::SinceViewed, cx))
            .child(variant_button("End of day", Variant::EndOfDay, cx))
            .child(div().flex_1());
        if self.variant == Variant::SinceViewed {
            header = header.child(
                div()
                    .relative()
                    .child(
                        Button::new("brief-seen")
                            .small()
                            .primary()
                            .label(if self.seen { "Seen" } else { "Mark as seen" })
                            .disabled(self.seen || !matches!(self.loaded, Some(Ok(_))))
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.mark_seen(cx)),
                            ),
                    )
                    .children(pulse(
                        "brief-seen-pulse",
                        self.pulses.count("seen"),
                        theme.success,
                    )),
            );
        }

        let muted = |t: String| {
            div()
                .text_size(text::SMALL)
                .text_color(theme.muted_foreground)
                .child(t)
        };
        let mut list = div()
            .id("brief-scroll")
            .flex()
            .flex_col()
            .gap(space::SM)
            .max_h(px(480.0));
        let status = match &self.loaded {
            None => busy_after(muted("Reading\u{2026}".into()), "brief-reading").into_any_element(),
            Some(Err(e)) => muted(format!("No brief: {e}")).into_any_element(),
            Some(Ok(l)) => {
                let line = if l.cards.is_empty() {
                    "Nothing new.".to_owned()
                } else {
                    let window = match self.variant {
                        Variant::SinceViewed => format!("Since {}", l.since.date()),
                        Variant::EndOfDay => "Last 24 hours".to_owned(),
                    };
                    format!("{window}: {}", counts_line(&l.cards))
                };
                let mut col = div().flex().flex_col().child(muted(line));
                if let Some((k, e)) = &self.failed
                    && l.key.as_ref() == Some(k)
                {
                    col = col.child(muted(format!("No {e}")));
                }
                list = list.children(self.render_cards(l, &theme, window, cx));
                col.into_any_element()
            }
        };

        div()
            .id("brief-panel")
            .key_context("KilnBrief")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &CloseBrief, window, cx| this.dismiss(window, cx)))
            .occlude()
            .flex()
            .flex_col()
            .gap(space::SM)
            .p(space::SM)
            .w(px(480.0))
            .rounded(radius::LG)
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .shadow_lg()
            .child(header)
            .child(status)
            .child(list.overflow_y_scrollbar().scroll_bounce(true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kiln_core::catchup::{Inputs, compose};

    #[test]
    fn the_counts_line_names_decisions_and_failures_first() {
        let cards = compose(&Inputs::default(), OffsetDateTime::UNIX_EPOCH, false).cards();
        assert_eq!(
            counts_line(&cards),
            "0 to decide, 0 failed, 0 done, 0 other"
        );
    }
}
