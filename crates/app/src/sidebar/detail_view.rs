use super::COMMENTS_SHOWN;
use super::TicketsSidebar;
use super::detail::Detail;
use super::edits::allowed_by_line;
use super::open::body_text;
use crate::markdown::Checks;
use crate::markdown::DocRender;
use crate::markdown::render_doc;
use crate::motion::expand;
use crate::motion::pulse;
use crate::motion::wipe_in;
use crate::tickets_model::format_unix;
use crate::tickets_model::relations;
use crate::tickets_model::sessions_for;
use crate::tokens::HIT_TARGET;
use crate::tokens::QUIET_OPACITY;
use crate::tokens::radius;
use crate::tokens::space;
use crate::tokens::text;
use crate::ui::Pulses;
use crate::ui::hit_box;
use crate::usage_line::Subject;
use crate::usage_line::usage_line;
use gpui::AnyElement;
use gpui::App;
use gpui::ClickEvent;
use gpui::Context;
use gpui::FontWeight;
use gpui::SharedString;
use gpui::Window;
use gpui::div;
use gpui::prelude::*;
use gpui::px;
use gpui_component::ActiveTheme;
use gpui_component::Selectable;
use gpui_component::Sizable;
use gpui_component::button::Button;
use gpui_component::button::ButtonVariants;
use gpui_component::checkbox::Checkbox;
use gpui_component::input::Input;
use gpui_component::scroll::ScrollableElement;
use gpui_component::switch::Switch;
use kiln_core::session::SessionState;
use kiln_core::ticket::Criterion;
use kiln_core::ticket::Priority;
use kiln_core::ticket::State;
use kiln_core::ticket::Ticket;
use kiln_core::ticket::criteria;
use kiln_core::ticket::is_agent_ready_label;
use kiln_core::workdoc::DocKind;
use kiln_core::workdoc::WorkingDoc;
use std::rc::Rc;

pub(super) fn heading(label: &'static str, theme: &gpui_component::Theme) -> gpui::Div {
    div()
        .pt(space::XS)
        .text_size(text::CAPTION)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.muted_foreground)
        .child(label.to_uppercase())
}

pub(super) fn chip(label: &str, theme: &gpui_component::Theme) -> gpui::Div {
    div()
        .flex_none()
        .px(space::XS)
        .rounded(radius::SM)
        .bg(theme.secondary)
        .text_size(text::CAPTION)
        .text_color(theme.muted_foreground)
        .child(label.to_owned())
}

/// A `relative()` row of the detail that pulses `key` after a success.
pub(super) fn pulsing(
    pulses: &Pulses,
    key: &'static str,
    theme: &gpui_component::Theme,
    row: gpui::Div,
) -> gpui::Div {
    row.relative()
        .children(pulse(key, pulses.count(key), theme.primary))
}

impl TicketsSidebar {
    pub(super) fn render_detail(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(d) = &self.detail else {
            return div().into_any_element();
        };
        let t = &d.ticket;
        let mut col = div()
            .id("ticket-detail")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(space::SM)
            .p(space::SM);

        col = col.child(self.render_title(d, &theme));
        col = col.child(self.render_states(t, &theme, cx));
        col = col.child(self.render_close_reason(d, &theme, window, cx));
        col = col.child(self.render_priority(t, &theme, cx));
        col = col.child(self.render_agent_ready(d, &theme, cx));
        col = col.child(self.render_repo(d, window, cx));
        col = col.child(self.render_result_cards(d, &theme, cx));
        col = col.children(self.render_labels(t, &theme, cx));
        col = col.children(self.render_relations(d, &theme, cx));
        col = col.child(self.render_actions(d, cx));
        col = col.children(Self::render_error(d, &theme));
        col = col.children(self.render_usage(d, window, cx));
        col = col.child(d.timeline.clone());
        col = col.children(self.render_sessions(d, &theme));
        col = col.children(Self::render_body(d, &theme, cx));
        col = col.children(self.render_comments(t, &theme));
        Self::render_frame(d, col, &theme, cx)
    }

    fn render_title(&self, d: &Detail, theme: &gpui_component::Theme) -> gpui::Div {
        let mut title = pulsing(&self.pulses, "title", theme, div())
            .flex()
            .flex_col()
            .gap(space::XS)
            .child(Input::new(&self.title));
        if d.disk_note {
            title = title.child(
                div()
                    .text_xs()
                    .text_color(theme.warning)
                    .child("Title changed on disk; your text is kept. Enter saves it."),
            );
        }
        title
    }

    fn render_states(
        &self,
        t: &Ticket,
        theme: &gpui_component::Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut states = pulsing(&self.pulses, "state", theme, div())
            .flex()
            .flex_wrap()
            .items_center()
            .gap(space::XS);
        for (state, label) in [
            (State::NotStarted, "Todo"),
            (State::InProgress, "In Progress"),
            (State::Done, "Done"),
        ] {
            states = states.child(
                Button::new(label)
                    .small()
                    .h(HIT_TARGET)
                    .ghost()
                    .label(label)
                    .selected(t.state == state)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if state == State::Done {
                            this.begin_close(cx);
                        } else {
                            this.set_state(state, None, cx);
                        }
                    })),
            );
        }
        states
    }

    fn render_close_reason(
        &self,
        d: &Detail,
        theme: &gpui_component::Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let reason = div()
            .flex()
            .flex_col()
            .gap(space::XS)
            .child(Input::new(&self.reason))
            .child(
                div()
                    .flex()
                    .gap(space::SM)
                    .child(
                        Button::new("close-confirm")
                            .small()
                            .h(HIT_TARGET)
                            .primary()
                            .label("Close ticket")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                let r = this.reason.read(cx).value().trim().to_owned();
                                this.set_state(State::Done, Some(r), cx);
                            })),
                    )
                    .child(
                        Button::new("close-cancel")
                            .small()
                            .h(HIT_TARGET)
                            .ghost()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                if let Some(d) = &mut this.detail {
                                    d.closing = false;
                                }
                                cx.notify();
                            })),
                    ),
            );
        let mut close = div().flex().flex_col();
        close = close.child(expand("close-reason", d.closing, reason, window, cx));
        if !d.closing
            && let Some(r) = &d.ticket.close_reason
        {
            close = close.child(
                div()
                    .text_size(text::SMALL)
                    .text_color(theme.muted_foreground)
                    .child(format!("Closed: {r}")),
            );
        }
        close
    }

    fn render_priority(
        &self,
        t: &Ticket,
        theme: &gpui_component::Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut prio = pulsing(&self.pulses, "priority", theme, div())
            .flex()
            .flex_wrap()
            .items_center()
            .gap(space::XS);
        prio = prio.child(
            div()
                .w(px(60.0))
                .text_size(text::SMALL)
                .text_color(theme.muted_foreground)
                .child("Priority"),
        );
        for (p, label) in [
            (None, "none"),
            (Some(Priority::Low), "low"),
            (Some(Priority::Medium), "medium"),
            (Some(Priority::High), "high"),
            (Some(Priority::Urgent), "urgent"),
        ] {
            prio = prio.child(
                Button::new(SharedString::from(format!("prio-{label}")))
                    .xsmall()
                    .h(HIT_TARGET)
                    .min_w(HIT_TARGET)
                    .ghost()
                    .label(label)
                    .selected(t.priority == p)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_priority(p, cx);
                    })),
            );
        }
        prio
    }

    fn render_agent_ready(
        &self,
        d: &Detail,
        theme: &gpui_component::Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let labelled = d.ticket.labels.iter().any(|l| is_agent_ready_label(l));
        pulsing(&self.pulses, "agent-ready", theme, div())
            .flex()
            .flex_col()
            .child(
                div()
                    .min_h(HIT_TARGET)
                    .flex()
                    .items_center()
                    .gap(space::XS)
                    .child(
                        Switch::new("agent-ready")
                            .label("agent-ready: a Ghost may work on this")
                            .checked(d.agent_ready == Some(true))
                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                this.set_agent_ready(*on, cx);
                            })),
                    )
                    .children(d.allowed_by.as_ref().map(|by| {
                        div()
                            .text_size(text::SMALL)
                            .text_color(theme.muted_foreground)
                            .child(allowed_by_line(by))
                    })),
            )
            .children((labelled && d.agent_ready == Some(false)).then(|| {
                div()
                    .text_size(text::SMALL)
                    .text_color(theme.muted_foreground)
                    .child(
                        "Labelled, but not allowed for this repository and folder. Switch \
                             it on to allow it.",
                    )
            }))
    }

    fn render_result_cards(
        &self,
        d: &Detail,
        theme: &gpui_component::Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        pulsing(&self.pulses, "result-cards", theme, div()).child(
            Checkbox::new("result-cards")
                .min_h(HIT_TARGET)
                .py(space::XS)
                .label("Result cards")
                .checked(d.result_cards)
                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                    this.set_result_cards(*checked, cx);
                })),
        )
    }

    fn render_labels(
        &self,
        t: &Ticket,
        theme: &gpui_component::Theme,
        cx: &mut Context<Self>,
    ) -> [gpui::Div; 2] {
        let mut labels = pulsing(&self.pulses, "labels", theme, div())
            .flex()
            .flex_wrap()
            .items_center()
            .gap(space::XS);
        for l in &t.labels {
            let name = l.clone();
            labels = labels.child(
                div()
                    .id(SharedString::from(format!("label-{l}")))
                    .h(HIT_TARGET)
                    .flex()
                    .items_center()
                    .px(space::SM)
                    .rounded(radius::SM)
                    .bg(theme.secondary)
                    .text_size(text::SMALL)
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.list_hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.remove_label(&name, cx);
                    }))
                    .child(format!("{l} x")),
            );
        }
        [labels, div().w(px(150.0)).child(Input::new(&self.label))]
    }

    fn render_relations(
        &self,
        d: &Detail,
        theme: &gpui_component::Theme,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::Div> {
        let t = &d.ticket;
        let rel = relations(&self.snapshot, &d.id);
        let mut rows = Vec::new();
        let groups: [(&'static str, Vec<String>); 5] = [
            ("Blocks", t.blocks.iter().map(ToString::to_string).collect()),
            ("Blocked by", rel.blocked_by),
            ("Parent", t.parent.iter().map(ToString::to_string).collect()),
            ("Children", rel.children),
            (
                "Found from",
                t.discovered_from.iter().map(ToString::to_string).collect(),
            ),
        ];
        for (label, ids) in groups {
            if ids.is_empty() {
                continue;
            }
            let mut r = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(space::XS)
                .child(
                    div()
                        .w(px(70.0))
                        .flex_none()
                        .text_size(text::SMALL)
                        .text_color(theme.muted_foreground)
                        .child(label),
                );
            for id in ids {
                r = r.child(self.relation_link(label, &id, cx));
            }
            rows.push(r);
        }
        rows
    }

    fn render_actions(&self, d: &Detail, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(space::XS)
            .child(
                Button::new("start-session")
                    .small()
                    .h(HIT_TARGET)
                    .primary()
                    .label("Start Session")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.start_session(cx))),
            )
            .child(
                Button::new("working-doc")
                    .small()
                    .h(HIT_TARGET)
                    .ghost()
                    .label(if d.doc.is_some() {
                        "Working Doc"
                    } else {
                        "Create Working Doc"
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let create = this.detail.as_ref().is_some_and(|d| d.doc.is_none());
                        this.open_working_doc(create, cx);
                    })),
            )
            .children(match &d.doc {
                Some(WorkingDoc::File {
                    path,
                    kind: DocKind::Html,
                }) => {
                    let path = path.clone();
                    Some(
                        Button::new("working-doc-source")
                            .small()
                            .h(HIT_TARGET)
                            .ghost()
                            .label("Open as file")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.open_doc_as_file(&path, cx)
                            })),
                    )
                }
                _ => None,
            })
            .child(
                Button::new("open-editor")
                    .small()
                    .h(HIT_TARGET)
                    .ghost()
                    .label("Open in editor")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open_in_editor(cx))),
            )
    }

    fn render_error(d: &Detail, theme: &gpui_component::Theme) -> Option<gpui::Div> {
        d.error.as_ref().map(|e| {
            div()
                .text_size(text::SMALL)
                .text_color(theme.danger)
                .child(e.clone())
        })
    }

    /// At `let subject = Subject::Ticket(d.id.to_string());`: What its Sessions used, as of the
    /// last poll.
    fn render_usage(
        &self,
        d: &Detail,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let subject = Subject::Ticket(d.id.to_string());
        let total = self.area.read(cx).usage_totals().get(&subject).cloned()?;
        let toggle = cx.listener(|this, _: &ClickEvent, _, cx| {
            if let Some(d) = &mut this.detail {
                d.usage_open = !d.usage_open;
            }
            cx.notify();
        });
        Some(
            usage_line(
                "detail-usage",
                &subject,
                &total,
                None,
                d.usage_open,
                toggle,
                window,
                cx,
            )
            .into_any_element(),
        )
    }

    /// At `s = s.child`: Running Sessions lead; ended ones stay quiet.
    fn render_sessions(&self, d: &Detail, theme: &gpui_component::Theme) -> Option<gpui::Div> {
        let sessions = sessions_for(&self.snapshot.sessions, &d.id.to_string());
        (!sessions.is_empty()).then(|| {
            let mut s = div()
                .flex()
                .flex_col()
                .gap(space::XS)
                .child(heading("Sessions", theme));
            for rec in sessions.iter().take(5) {
                let state = match rec.state {
                    SessionState::Starting => "starting",
                    SessionState::Running => "running",
                    SessionState::Ended => "ended",
                };
                s = s.child(
                    div()
                        .text_size(text::SMALL)
                        .text_color(theme.muted_foreground)
                        .when(rec.state == SessionState::Ended, |d| {
                            d.opacity(QUIET_OPACITY)
                        })
                        .child(format!(
                            "{state}, started {}",
                            format_unix(rec.started_at.unix_timestamp())
                        )),
                );
            }
            s
        })
    }

    fn render_body(
        d: &Detail,
        theme: &gpui_component::Theme,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        (!d.body.blocks.is_empty()).then(|| {
            // Read from the same text as `d.body`, so the offsets match.
            let found = criteria(&body_text(d.ticket.body()));
            let marks = found.iter().map(Criterion::mark).collect();
            let this = cx.entity();
            let on_check = move |i: usize, _: &mut Window, cx: &mut App| {
                let Some(c) = found.get(i) else { return };
                let (text, ticked) = (c.text.clone(), !c.ticked);
                this.update(cx, |s, cx| s.tick_criterion(i + 1, text, ticked, cx));
            };
            let mut r = DocRender {
                theme,
                id: "detail-body",
                link_clicked: Rc::default(),
                checks: Some(Checks {
                    marks,
                    on_check: Rc::new(on_check),
                }),
                on_action: None,
                on_link: None,
                on_diagram: None,
                editing: None,
                dir: d.path.parent(),
                selectable: false,
            };
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(heading("Description", theme))
                .child(render_doc(&d.body, &mut r))
        })
    }

    fn render_comments(&self, t: &Ticket, theme: &gpui_component::Theme) -> [AnyElement; 2] {
        let mut comments = pulsing(&self.pulses, "comments", theme, div())
            .flex()
            .flex_col()
            .gap(space::SM)
            .child(heading("Comments", theme));
        let skip = t.comments.len().saturating_sub(COMMENTS_SHOWN);
        for c in t.comments.iter().skip(skip) {
            comments = comments.child(
                div()
                    .text_size(text::BODY)
                    .child(
                        div()
                            .text_size(text::CAPTION)
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "{}, {}",
                                c.author,
                                format_unix(c.at.unix_timestamp())
                            )),
                    )
                    .child(c.text.clone()),
            );
        }
        [
            comments.into_any_element(),
            Input::new(&self.comment).into_any_element(),
        ]
    }

    fn render_frame(
        d: &Detail,
        col: gpui::Stateful<gpui::Div>,
        theme: &gpui_component::Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let detail = div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(space::SM)
                    .px(space::SM)
                    .py(space::XS)
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        Button::new("detail-back")
                            .small()
                            .h(HIT_TARGET)
                            .ghost()
                            .label("Back")
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.close_detail(cx)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(text::SMALL)
                            .font_family(theme.mono_font_family.clone())
                            .child(d.id.to_string()),
                    ),
            )
            .child(col.overflow_y_scrollbar().scroll_bounce(true));
        wipe_in(SharedString::from(format!("detail-{}", d.id)), detail).into_any_element()
    }

    /// A Ticket ID in the detail: clickable when the index knows it.
    pub(super) fn relation_link(&self, kind: &str, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let known = self
            .snapshot
            .tickets
            .iter()
            .any(|k| k.id.to_string().eq_ignore_ascii_case(id));
        if !known {
            return div()
                .px(space::XS)
                .text_size(text::BODY)
                .text_color(theme.muted_foreground)
                .child(id.to_owned())
                .into_any_element();
        }
        let name = id.to_owned();
        hit_box()
            .id(SharedString::from(format!("rel-{kind}-{id}")))
            .px(space::XS)
            .rounded(radius::SM)
            .cursor_pointer()
            .text_size(text::BODY)
            .text_color(theme.primary)
            .hover(|s| s.bg(theme.list_hover))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.open_detail(&name, cx);
            }))
            .child(id.to_owned())
            .into_any_element()
    }
}
