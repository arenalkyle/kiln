//! The offer to restore the last Sessions: one line above the panes, and the list that grows out
//! of it (ADR-0017). Nothing is started without a click.

use std::collections::BTreeSet;
use std::path::Path;

use gpui::{
    AnyElement, Context, Entity, IntoElement, Render, SharedString, Subscription, Window, div,
    prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::{ActiveTheme, Disableable, Icon, Sizable};
use kiln_core::restore::{Blocked, CacheState, Item, TabKind};
use kiln_core::session::Binding;

use crate::motion::{grow, wipe_in};
use crate::terminal_area::TerminalArea;
use crate::tokens::{HIT_TARGET, space};

const LIST_HEIGHT: f32 = 240.0;
/// Narrower than this the cost moves to a line of its own: it is never cut off.
const COST_WIDTH: f32 = 240.0;

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// "Last time: 3 Claude conversations, 2 shells".
pub fn summary_text(items: &[Item]) -> String {
    let claude = items.iter().filter(|i| i.kind == TabKind::Claude).count();
    let shells = items.len() - claude;
    let mut parts = Vec::new();
    if claude > 0 {
        parts.push(plural(
            claude,
            "Claude conversation",
            "Claude conversations",
        ));
    }
    if shells > 0 {
        parts.push(plural(shells, "shell", "shells"));
    }
    format!("Last time: {}", parts.join(", "))
}

fn tokens_text(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..999_500 => format!("{}k", (n + 500) / 1000),
        _ => format!("{:.1}M", n as f64 / 1_000_000.0),
    }
}

/// What the chosen conversations cost before the click; `None` when none comes back.
pub fn cost_text<'a>(items: impl Iterator<Item = &'a Item>) -> Option<String> {
    let claude: Vec<&Item> = items
        .filter(|i| i.kind == TabKind::Claude && i.blocked.is_none())
        .collect();
    if claude.is_empty() {
        return None;
    }
    let tokens: u64 = claude.iter().filter_map(|i| i.tokens).sum();
    let what = if tokens == 0 {
        "its whole conversation".to_owned()
    } else if claude.iter().any(|i| i.tokens.is_none()) {
        format!("over {} tokens in all", tokens_text(tokens))
    } else {
        format!("about {} tokens in all", tokens_text(tokens))
    };
    let count = |f: fn(&CacheState) -> bool| {
        claude
            .iter()
            .filter(|i| i.cache.as_ref().is_some_and(f))
            .count()
    };
    let expired = count(|c| *c == CacheState::Expired);
    let warm = count(|c| matches!(c, CacheState::Warm { .. }));
    let cache = if expired == claude.len() {
        "the cache has expired"
    } else if warm == claude.len() {
        "the cache is still warm"
    } else if expired > 0 {
        "the cache has expired for some"
    } else {
        "the cache may have expired"
    };
    Some(format!("the next message in each re-reads {what}; {cache}"))
}

pub fn reason_text(blocked: Blocked) -> &'static str {
    match blocked {
        Blocked::FolderGone => "the folder is gone",
        Blocked::TranscriptGone => "the transcript is gone",
        Blocked::AlreadyOpen => "already open",
        Blocked::NotClaude => "the agent is not Claude",
    }
}

fn age_text(seconds: i64) -> String {
    match seconds.max(0) {
        s @ 0..3600 => format!("{} min ago", s / 60),
        s @ 3600..86_400 => format!("{} h ago", s / 3600),
        s => format!("{} d ago", s / 86_400),
    }
}

/// One row of the list.
pub fn item_text(item: &Item) -> String {
    let folder = |p: &Path| p.display().to_string();
    let mut parts = match item.kind {
        TabKind::Claude => vec!["Claude".to_owned(), folder(&item.cwd)],
        TabKind::Shell => vec!["new shell in this folder".to_owned(), folder(&item.cwd)],
    };
    if let Some(Binding::Ticket(id) | Binding::External { id, .. }) = &item.binding {
        parts.push(id.clone());
    }
    if item.kind == TabKind::Claude {
        if let Some(age) = item.age {
            parts.push(age_text(age.whole_seconds()));
        }
        if let Some(tokens) = item.tokens {
            parts.push(format!("{} tokens", tokens_text(tokens)));
        }
    }
    if let Some(blocked) = item.blocked {
        parts.push(reason_text(blocked).to_owned());
    }
    parts.join(" · ")
}

pub struct RestoreBar {
    area: Entity<TerminalArea>,
    listed: bool,
    unchecked: BTreeSet<usize>,
    /// Where the restore button was painted, for tests to click it.
    #[cfg(test)]
    pub button: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    _area: Subscription,
}

impl RestoreBar {
    pub fn new(area: Entity<TerminalArea>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&area, |_, _, cx| cx.notify());
        Self {
            area,
            listed: false,
            unchecked: BTreeSet::new(),
            #[cfg(test)]
            button: Default::default(),
            _area: sub,
        }
    }

    /// The items the button restores: all that can come back, less those unchecked in the list.
    pub fn chosen(&self, items: &[Item]) -> BTreeSet<usize> {
        (0..items.len())
            .filter(|i| items[*i].blocked.is_none())
            .filter(|i| !self.listed || !self.unchecked.contains(i))
            .collect()
    }

    pub fn toggle_list(&mut self, cx: &mut Context<Self>) {
        self.listed = !self.listed;
        cx.notify();
    }

    pub fn check(&mut self, item: usize, on: bool, cx: &mut Context<Self>) {
        if on {
            self.unchecked.remove(&item);
        } else {
            self.unchecked.insert(item);
        }
        cx.notify();
    }

    fn restore(&mut self, cx: &mut Context<Self>) {
        let Some(offer) = self.area.read(cx).restore_offer().cloned() else {
            return;
        };
        let chosen = self.chosen(&offer.items);
        self.area.update(cx, |a, cx| a.restore_run(&chosen, cx));
    }

    fn list(&self, items: &[Item], cx: &mut Context<Self>) -> AnyElement {
        let rows = items.iter().enumerate().map(|(i, item)| {
            let can = item.blocked.is_none();
            Checkbox::new(SharedString::from(format!("restore-item-{i}")))
                .min_h(HIT_TARGET)
                .py(space::XS)
                .label(item_text(item))
                .checked(can && !self.unchecked.contains(&i))
                .disabled(!can)
                .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                    this.check(i, *checked, cx);
                }))
        });
        div()
            .id("restore-list")
            .max_h(px(LIST_HEIGHT))
            .overflow_y_scroll()
            .px_2()
            .children(rows)
            .into_any_element()
    }
}

impl Render for RestoreBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let area = self.area.read(cx);
        let (offer, progress) = (area.restore_offer().cloned(), area.restore_progress());
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let line = || {
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py(space::XS)
                .text_sm()
        };
        let mut bar = div().flex().flex_col().flex_none();
        if let Some((n, total)) = progress {
            return bar
                .border_b_1()
                .border_color(border)
                .child(line().child(format!("Restoring {n} of {total}")));
        }
        let list = offer
            .as_ref()
            .filter(|_| self.listed)
            .map(|o| self.list(&o.items, cx));
        let list = grow(
            "restore-list-grow",
            list.is_some(),
            false,
            list.unwrap_or_else(|| div().into_any_element()),
            window,
            cx,
        );
        let Some(offer) = offer else {
            return bar;
        };
        let chosen = self.chosen(&offer.items);
        let cost = cost_text(chosen.iter().map(|i| &offer.items[*i]));
        let restore = Button::new("restore-run")
            .primary()
            .small()
            .label(if self.listed {
                "Restore selected"
            } else {
                "Restore last Sessions"
            })
            .disabled(chosen.is_empty())
            .on_click(cx.listener(|this, _, _, cx| this.restore(cx)));
        #[cfg(test)]
        let restore = {
            let at = self.button.clone();
            div().relative().child(restore).child(
                gpui::canvas(move |bounds, _, _| at.set(bounds), |_, _, _, _| ())
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            )
        };
        let top = line()
            .flex_wrap()
            .child(div().flex_none().child(summary_text(&offer.items)))
            .child(
                div()
                    .flex_1()
                    .min_w(px(COST_WIDTH))
                    .text_color(muted)
                    .children(cost),
            )
            .child(restore)
            .child(
                Button::new("restore-choose")
                    .ghost()
                    .small()
                    .label("Choose…")
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_list(cx))),
            )
            .child(
                Button::new("restore-close")
                    .ghost()
                    .small()
                    .h(HIT_TARGET)
                    .w(HIT_TARGET)
                    .icon(Icon::empty().path("icons/close.svg"))
                    .tooltip("Close. This offer does not come back.")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.area.update(cx, |a, cx| a.restore_dismiss(cx));
                    })),
            );
        bar = bar
            .border_b_1()
            .border_color(border)
            .child(wipe_in("restore-line", top));
        bar.children(list)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use kiln_core::time::Duration;

    use super::*;

    fn item(kind: TabKind, tokens: Option<u64>, cache: Option<CacheState>) -> Item {
        Item {
            kind,
            cwd: PathBuf::from("repo"),
            binding: Some(Binding::Ticket("T-1".into())),
            conversation: None,
            age: Some(Duration::hours(2)),
            tokens,
            cache,
            number: None,
            blocked: None,
        }
    }

    #[test]
    fn the_line_counts_both_kinds_and_says_the_cost() {
        let claude = |t, c| item(TabKind::Claude, Some(t), Some(c));
        let items = [
            claude(200_000, CacheState::Expired),
            claude(210_000, CacheState::Expired),
            item(TabKind::Shell, None, None),
        ];
        assert_eq!(
            summary_text(&items),
            "Last time: 2 Claude conversations, 1 shell"
        );
        assert_eq!(
            cost_text(items.iter()).as_deref(),
            Some(
                "the next message in each re-reads about 410k tokens in all; the cache has expired"
            )
        );
        let mixed = [
            claude(10, CacheState::Expired),
            claude(10, CacheState::Warm { minutes: 3 }),
        ];
        assert!(cost_text(mixed.iter()).is_some_and(|c| c.ends_with("expired for some")));
        assert_eq!(cost_text(items[2..].iter()), None);
    }

    #[test]
    fn a_row_names_its_kind_ticket_and_reason() {
        let mut claude = item(TabKind::Claude, Some(120_000), None);
        assert_eq!(
            item_text(&claude),
            "Claude · repo · T-1 · 2 h ago · 120k tokens"
        );
        claude.blocked = Some(Blocked::TranscriptGone);
        assert!(item_text(&claude).ends_with("the transcript is gone"));
        let shell = item(TabKind::Shell, None, None);
        assert_eq!(item_text(&shell), "new shell in this folder · repo · T-1");
    }
}
