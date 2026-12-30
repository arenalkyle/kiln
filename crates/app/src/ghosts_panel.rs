//! The Ghosts panel (59.1, `docs/UI.md`, "Ghosts panel"): a row per Ticket a Ghost works or
//! will work, which grows into what it did. The rows are `ghosts_model`'s.

use std::collections::HashSet;

use gpui::accesskit::Role;
use gpui::{
    AnyElement, Context, Entity, EventEmitter, FontWeight, IntoElement, Render, ScrollHandle,
    SharedString, Subscription, Window, div, prelude::*, px, relative,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::menu::{DropdownMenu, PopupMenuItem};
use gpui_component::switch::Switch;
use gpui_component::{ActiveTheme, Disableable, Icon, Selectable, Sizable};
use kiln_core::settings::Side;
use kiln_core::time::OffsetDateTime;
use kiln_core::usage::format_tokens;

use crate::ghosts_model::{Group, Row, Snapshot, lasted};
use crate::graph_tree::GraphTree;
use crate::motion::{expand, wipe_in_from_side};
use crate::terminal_area::TerminalArea;
use crate::tokens::{HIT_TARGET, radius, space, text};
use crate::ui::paint_probe;

pub enum GhostsEvent {
    Close,
    /// The user wants to turn Ghosts on.
    Settings,
    /// The user takes the Ticket over.
    Open(String),
    SetOn(bool),
    SetBuild(String),
    SetReview(String),
}

fn model_choices(current: &str) -> Vec<String> {
    let mut all = ["haiku", "sonnet", "opus"].map(str::to_owned).to_vec();
    if !all.iter().any(|model| model == current) {
        all.push(current.to_owned());
    }
    all
}

fn working(view: &Snapshot) -> Vec<String> {
    view.rows
        .iter()
        .filter(|r| r.group == Group::Working && r.can_stop)
        .map(|r| r.ticket.clone())
        .collect()
}

#[cfg(test)]
type Marks = std::rc::Rc<
    std::cell::RefCell<std::collections::HashMap<&'static str, gpui::Bounds<gpui::Pixels>>>,
>;

pub struct GhostsPanel {
    area: Entity<TerminalArea>,
    on_right: bool,
    /// The grown rows' Tickets.
    open: HashSet<String>,
    scroll: ScrollHandle,
    /// The second view, and whether it is the one shown.
    tree: Entity<GraphTree>,
    show_tree: bool,
    asking_stop: bool,
    #[cfg(test)]
    marks: Marks,
    _sub: Subscription,
}

impl EventEmitter<GhostsEvent> for GhostsPanel {}

impl GhostsPanel {
    pub fn new(area: Entity<TerminalArea>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&area, |_, _, cx| cx.notify());
        let tree = cx.new(|cx| GraphTree::new(area.clone(), cx));
        Self {
            tree,
            show_tree: false,
            asking_stop: false,
            area,
            on_right: true,
            open: HashSet::new(),
            scroll: ScrollHandle::new(),
            #[cfg(test)]
            marks: Marks::default(),
            _sub: sub,
        }
    }

    pub fn press_stop_all(&mut self, cx: &mut Context<Self>) {
        let tickets = working(self.area.read(cx).ghosts());
        if tickets.is_empty() {
            return;
        }
        self.asking_stop = !self.asking_stop;
        if !self.asking_stop {
            self.area.update(cx, |a, _| {
                for ticket in &tickets {
                    if let Err(e) = a.stop_ghost(ticket) {
                        eprintln!("kiln: cannot stop the Ghost on {ticket}: {e}");
                    }
                }
            });
        }
        cx.notify();
    }

    #[cfg(test)]
    fn mark(&self, name: &'static str) -> impl IntoElement + use<> {
        let marks = self.marks.clone();
        gpui::canvas(
            move |bounds, _, _| {
                marks.borrow_mut().insert(name, bounds);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    #[cfg(not(test))]
    fn mark(&self, _: &'static str) -> impl IntoElement + use<> {
        gpui::Empty
    }

    #[cfg(test)]
    pub(crate) fn mark_bounds(&self, name: &str) -> Option<gpui::Bounds<gpui::Pixels>> {
        self.marks.borrow().get(name).copied()
    }

    pub fn set_side(&mut self, side: Side, cx: &mut Context<Self>) {
        self.on_right = side == Side::Right;
        cx.notify();
    }

    /// Grows the Ticket's row, or lets it shrink back.
    pub fn toggle(&mut self, ticket: &str, cx: &mut Context<Self>) {
        if !self.open.remove(ticket) {
            self.open.insert(ticket.to_owned());
        }
        cx.notify();
    }

    /// Shows the Tree view, or the list of Ghosts.
    pub fn set_tree(&mut self, tree: bool, cx: &mut Context<Self>) {
        self.show_tree = tree;
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn shows_tree(&self) -> bool {
        self.show_tree
    }

    #[cfg(test)]
    pub(crate) fn tree(&self) -> &Entity<GraphTree> {
        &self.tree
    }

    #[cfg(test)]
    pub(crate) fn scroll(&self) -> &ScrollHandle {
        &self.scroll
    }

    fn details(&self, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, accent) = (theme.muted_foreground, theme.primary);
        let total: u64 = row.passed.iter().map(|p| p.tokens).sum();
        let line = |words: String| div().text_color(muted).child(words);
        let shares = (total > 0).then(|| {
            let bars = row.passed.iter().enumerate().map(|(i, p)| {
                let share = p.tokens as f32 / total as f32;
                let color = accent.opacity(if i % 2 == 0 { 1.0 } else { 0.55 });
                div().h_full().w(relative(share)).bg(color)
            });
            div().flex().w_full().h(px(4.0)).children(bars)
        });
        let ticket = row.ticket.clone();
        let stop = row.can_stop.then(|| {
            Button::new(SharedString::from(format!("ghost-stop-{ticket}")))
                .label("Stop")
                .small()
                .h(HIT_TARGET)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let ticket = ticket.clone();
                    this.area.update(cx, |a, _| {
                        if let Err(e) = a.stop_ghost(&ticket) {
                            eprintln!("kiln: cannot stop the Ghost on {ticket}: {e}");
                        }
                    });
                }))
        });
        let ticket = row.ticket.clone();
        let start = row.can_start.then(|| {
            Button::new(SharedString::from(format!("ghost-start-{ticket}")))
                .label("Start")
                .small()
                .h(HIT_TARGET)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let ticket = ticket.clone();
                    this.area
                        .update(cx, |a, cx| a.start_ghost_noting(ticket, cx));
                }))
        });
        let ticket = row.ticket.clone();
        let take = row.can_open.then(|| {
            Button::new(SharedString::from(format!("ghost-open-{ticket}")))
                .label("Open")
                .small()
                .h(HIT_TARGET)
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(GhostsEvent::Open(ticket.clone()));
                }))
        });
        let ticket = row.ticket.clone();
        let give = row.taken.then(|| {
            Button::new(SharedString::from(format!("ghost-give-{ticket}")))
                .label("Give back")
                .small()
                .h(HIT_TARGET)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let ticket = ticket.clone();
                    this.area.update(cx, |a, cx| a.give_back_ghost(&ticket, cx));
                }))
        });
        let pr = row.pr.clone().map(|(_, url)| {
            Button::new(SharedString::from(format!("ghost-pr-{}", row.ticket)))
                .label("Pull request")
                .icon(Icon::empty().path("icons/external-link.svg"))
                .small()
                .h(HIT_TARGET)
                .on_click(move |_, _, cx| cx.open_url(&url))
        });
        div()
            .flex()
            .flex_col()
            .gap(space::XS)
            .px(space::MD)
            .pb(space::SM)
            .text_size(text::SMALL)
            .children(row.passed.iter().map(|p| {
                let mut words = format!("{} · {}", p.label, lasted(p.secs));
                if p.tokens > 0 {
                    words = format!("{words} · about {} tokens", format_tokens(p.tokens));
                }
                line(words)
            }))
            .children(shares)
            .children(row.branch.as_ref().map(|b| line(format!("Branch {b}"))))
            .children(row.base.as_ref().map(|b| line(format!("Base {b}"))))
            .children(
                (!row.stack.is_empty())
                    .then(|| line(format!("Stack, bottom first: {}", row.stack.join(", ")))),
            )
            .children(row.doing.clone().map(|d| div().child(d)))
            .child(
                div()
                    .flex()
                    .gap(space::SM)
                    .children(take)
                    .children(give)
                    .children(start)
                    .children(stop)
                    .children(pr),
            )
            .into_any_element()
    }

    fn row(&self, row: &Row, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let open = self.open.contains(&row.ticket);
        let details = self.details(row, cx);
        let theme = cx.theme();
        let (muted, hover, border) = (theme.muted_foreground, theme.list_hover, theme.border);
        let tint = match row.group {
            Group::Waiting => theme.primary,
            Group::Failed => theme.danger,
            _ => muted,
        };
        let now = OffsetDateTime::now_utc().unix_timestamp();
        let mut facts = vec![row.stage.to_owned()];
        if !row.repo.is_empty() {
            facts.push(row.repo.clone());
        }
        if let Some((number, _)) = &row.pr {
            facts.push(format!("#{number}"));
        }
        if let Some(since) = row.since.filter(|_| row.group != Group::Finished) {
            facts.push(lasted(now - since));
        }
        if row.tokens > 0 {
            facts.push(format!("about {} tokens", format_tokens(row.tokens)));
        }
        let facts = facts.join(" · ");
        let name = format!("{} {}, {facts}", row.ticket, row.title);
        let ticket = row.ticket.clone();
        let head = div()
            .id(SharedString::from(format!("ghost-row-{ticket}")))
            .role(Role::Button)
            .aria_label(SharedString::from(name))
            .aria_expanded(open)
            .tab_index(0)
            .flex()
            .flex_col()
            .px(space::MD)
            .py(space::XS)
            .min_h(HIT_TARGET)
            .rounded(radius::MD)
            .hover(move |s| s.bg(hover))
            .focus_visible(move |s| s.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(&ticket, cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(space::XS)
                    .child(Icon::empty().path(row.icon).text_color(tint).small())
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .child(row.ticket.clone()),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(row.title.clone())),
            )
            .child(div().text_size(text::SMALL).text_color(muted).child(facts))
            .children(
                row.reason
                    .clone()
                    .map(|why| div().text_size(text::SMALL).child(why)),
            );
        let grown = SharedString::from(format!("ghost-grown-{}", row.ticket));
        div()
            .border_b_1()
            .border_color(border)
            .child(head)
            .child(expand(grown, open, details, window, cx))
            .into_any_element()
    }
}

impl Render for GhostsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        self.marks.borrow_mut().clear();
        let area = self.area.read(cx);
        let view = area.ghosts().clone();
        let settings = area.settings();
        let on = settings.as_ref().is_some_and(|s| s.ghosts.on);
        let working = working(&view).len();
        if working == 0 {
            self.asking_stop = false;
        }
        let rows: Vec<AnyElement> = view.rows.iter().map(|r| self.row(r, window, cx)).collect();
        let theme = cx.theme();
        let (sidebar, foreground, muted) =
            (theme.sidebar, theme.foreground, theme.muted_foreground);
        let (border, danger) = (theme.border, theme.danger);
        let show_tree = self.show_tree;
        let view_button = |id: &'static str, label: &'static str, tree: bool| {
            div()
                .child(
                    Button::new(id)
                        .label(label)
                        .ghost()
                        .selected(tree == show_tree)
                        .aria_selected(tree == show_tree)
                        .rounded(radius::MD)
                        .small()
                        .h(HIT_TARGET)
                        .on_click(cx.listener(move |this, _, _, cx| this.set_tree(tree, cx))),
                )
                .child(self.mark(id))
        };
        let views = div()
            .flex()
            .flex_none()
            .relative()
            .child(view_button("ghosts-view-list", "List", false))
            .child(view_button("ghosts-view-tree", "Tree", true))
            // The outline round both is laid over them, so the control stays as high as they are.
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .rounded(radius::MD)
                    .border_1()
                    .border_color(border),
            )
            .child(self.mark("ghosts-views"));
        let switch = Switch::new("ghosts-switch")
            .checked(on)
            .disabled(settings.is_none())
            .accessibility_label("Ghosts")
            .on_click(cx.listener(|_, on: &bool, _, cx| cx.emit(GhostsEvent::SetOn(*on))));
        let close = Button::new("ghosts-close")
            .ghost()
            .xsmall()
            .h(HIT_TARGET)
            .w(HIT_TARGET)
            .icon(Icon::empty().path("icons/window-close.svg"))
            .tooltip("Close")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(GhostsEvent::Close)));
        let title = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(space::SM)
            .px(space::MD)
            .pt(space::SM)
            .child(
                div()
                    .text_size(text::BODY)
                    .font_weight(FontWeight::BOLD)
                    .child("Ghosts")
                    .child(self.mark("ghosts-title")),
            )
            .child(
                div()
                    .h(HIT_TARGET)
                    .flex()
                    .items_center()
                    .child(switch)
                    .child(self.mark("ghosts-switch")),
            )
            .child(views)
            .child(
                div()
                    .ml_auto()
                    .child(close)
                    .child(self.mark("ghosts-close")),
            );
        let model_button = |id: &'static str,
                            name: &'static str,
                            tip: &'static str,
                            current: String,
                            event: fn(String) -> GhostsEvent| {
            let panel = cx.entity();
            let button = Button::new(id)
                .label(format!("{name}: {current}"))
                .small()
                .h(HIT_TARGET)
                .px(space::XS)
                .tooltip(tip)
                .dropdown_menu(move |menu, _, _| {
                    model_choices(&current)
                        .into_iter()
                        .fold(menu, |menu, choice| {
                            let panel = panel.clone();
                            let checked = choice == current;
                            let picked = choice.clone();
                            menu.item(PopupMenuItem::new(choice).checked(checked).on_click(
                                move |_, _, cx| {
                                    panel.update(cx, |_, cx| cx.emit(event(picked.clone())));
                                },
                            ))
                        })
                });
            div().child(button).child(self.mark(id))
        };
        let models = settings.map(|s| {
            div()
                .flex()
                .flex_wrap()
                .gap(space::XS)
                .px(space::MD)
                .child(model_button(
                    "ghosts-build",
                    "Build",
                    "Model that builds and fixes, for Ghosts and the Kit's builder",
                    s.models.build,
                    GhostsEvent::SetBuild,
                ))
                .child(model_button(
                    "ghosts-review",
                    "Review",
                    "Model that reviews, for Ghosts and the Kit's reviewer",
                    s.models.review,
                    GhostsEvent::SetReview,
                ))
        });
        let stop_all = (working > 0).then(|| {
            let label = match (self.asking_stop, working) {
                (false, _) => "Stop all".to_owned(),
                (true, 1) => "Stop 1 Ghost?".to_owned(),
                (true, n) => format!("Stop {n} Ghosts?"),
            };
            let button = Button::new("ghosts-stop-all")
                .label(label)
                .small()
                .h(HIT_TARGET)
                .on_click(cx.listener(|this, _, _, cx| this.press_stop_all(cx)));
            div()
                .flex()
                .justify_end()
                .px(space::MD)
                .py(space::XS)
                .child(button)
                .child(self.mark("ghosts-stop-all"))
        });
        let header = div()
            .flex()
            .flex_col()
            .gap(space::XS)
            .child(title)
            .children(models);
        let hint = (!on).then(|| {
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap(space::SM)
                .px(space::MD)
                .py(space::SM)
                .text_size(text::SMALL)
                .child("Ghosts are off, so no new step starts.")
                .child(
                    Button::new("ghosts-settings")
                        .label("Settings")
                        .small()
                        .h(HIT_TARGET)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(GhostsEvent::Settings))),
                )
        });
        let empty = (on && rows.is_empty()).then(|| {
            div()
                .px(space::MD)
                .py(space::SM)
                .text_size(text::SMALL)
                .text_color(muted)
                .child("No Ticket is allowed to a Ghost.")
        });
        let footer = div()
            .px(space::MD)
            .py(space::XS)
            .border_t_1()
            .border_color(border)
            .text_size(text::SMALL)
            .text_color(muted)
            .child(format!(
                "{} running of {} allowed · about {} tokens today",
                view.running,
                view.allowed,
                format_tokens(view.tokens_today)
            ));
        let body = div()
            .flex()
            .flex_col()
            .size_full()
            .child(header)
            .children(hint)
            .children(view.error.clone().map(|e| {
                div()
                    .flex()
                    .items_start()
                    .gap(space::XS)
                    .px(space::MD)
                    .py(space::XS)
                    .text_size(text::SMALL)
                    .text_color(danger)
                    .child(div().flex_1().min_w_0().child(e))
                    .child(
                        Button::new("ghosts-error-close")
                            .ghost()
                            .xsmall()
                            .h(HIT_TARGET)
                            .w(HIT_TARGET)
                            .icon(Icon::empty().path("icons/window-close.svg"))
                            .tooltip("Close")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.area.update(cx, |a, cx| a.dismiss_ghost_error(cx));
                            })),
                    )
            }))
            .child(
                div()
                    .id("ghosts-list")
                    .track_scroll(&self.scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .map(|list| {
                        if show_tree {
                            list.child(self.tree.clone())
                        } else {
                            list.children(empty).children(rows)
                        }
                    }),
            )
            .child(footer)
            .children(stop_all);
        div()
            .size_full()
            .bg(sidebar)
            .text_color(foreground)
            .child(wipe_in_from_side("ghosts-reveal", self.on_right, body))
            .child(paint_probe("ghosts"))
            .child(self.mark("ghosts-panel"))
    }
}

#[cfg(test)]
mod tests {
    use super::model_choices;

    #[test]
    fn a_stored_model_of_the_users_stays_a_choice() {
        assert_eq!(model_choices("haiku"), ["haiku", "sonnet", "opus"]);
        assert_eq!(
            model_choices("claude-fable-5"),
            ["haiku", "sonnet", "opus", "claude-fable-5"]
        );
    }
}
