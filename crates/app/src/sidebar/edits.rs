use super::TicketsSidebar;
use super::detail::existing_doc;
use super::open::open_in_default_app;
use crate::motion::busy_after;
use crate::terminal_area::DocTarget;
use crate::tokens::space;
use crate::tokens::text;
use gpui::AnyElement;
use gpui::Context;
use gpui::div;
use gpui::prelude::*;
use gpui_component::ActiveTheme;
use kiln_core::session::Binding;
use kiln_core::ticket::AGENT_READY_LABEL;
use kiln_core::ticket::Priority;
use kiln_core::ticket::State;
use kiln_core::ticket::TicketId;
use kiln_core::ticket::is_agent_ready_label;
use kiln_core::ticket::now_utc;
use kiln_core::ticket::switch_agent_ready;
use kiln_core::ticket::tick_criterion;
use kiln_core::windows::MAIN_WINDOW;
use std::path::Path;

pub(super) fn allowed_by_line(by: &TicketId) -> String {
    format!("Allowed by {by}")
}

impl TicketsSidebar {
    pub(super) fn render_saving(&self, cx: &Context<Self>) -> Option<AnyElement> {
        self.writes.busy().then(|| {
            busy_after(
                div()
                    .flex_none()
                    .px(space::SM)
                    .py(space::XS)
                    .text_size(text::SMALL)
                    .text_color(cx.theme().muted_foreground)
                    .child("Saving\u{2026}"),
                "sidebar-saving",
            )
            .into_any_element()
        })
    }

    /// Ticks or unticks criterion `n` (from 1) of the open Ticket, if it still reads `text`.
    pub fn tick_criterion(&mut self, n: usize, text: String, ticked: bool, cx: &mut Context<Self>) {
        let Some(d) = &self.detail else { return };
        let (ws, path, id) = (self.ws.clone(), d.path.clone(), d.id.to_string());
        let written = path.clone();
        self.write(
            &id.clone(),
            &format!("tick {n} {ticked}"),
            cx,
            move || tick_criterion(&ws, &path, n, &text, ticked),
            move |this, result, cx| {
                this.reload_detail(cx);
                match result {
                    Ok(_) => this
                        .area
                        .update(cx, |a, cx| a.set_plan_tick(&written, n, ticked, cx)),
                    Err(err) => match this.detail.as_mut().filter(|d| d.path == written) {
                        Some(d) => d.error = Some(err.to_string()),
                        None => this.notice = Some(format!("Could not save {id}: {err}")),
                    },
                }
                this.refresh(cx);
            },
        );
    }

    pub fn save_title(&mut self, text: &str, cx: &mut Context<Self>) {
        if text.is_empty() {
            if let Some(d) = &mut self.detail {
                d.error = Some("The title cannot be empty.".into());
            }
            cx.notify();
            return;
        }
        let title = text.to_owned();
        self.edit(
            "title",
            text,
            cx,
            move |t| {
                t.title = title;
                Ok(())
            },
            |this, _| {
                if let Some(d) = &mut this.detail {
                    d.disk_note = false;
                }
            },
        );
    }

    pub fn add_comment(&mut self, text: &str, cx: &mut Context<Self>) {
        if text.is_empty() {
            return;
        }
        let (comment, sent) = (text.to_owned(), text.to_owned());
        self.edit(
            "comments",
            text,
            cx,
            move |t| t.add_comment(now_utc(), "user", &comment),
            move |this, cx| {
                if this.comment.read(cx).value().trim() == sent {
                    let c = this.comment.clone();
                    this.set_input(&c, "");
                }
            },
        );
    }

    pub fn add_label(&mut self, text: &str, cx: &mut Context<Self>) {
        let label = text
            .trim_start_matches('#')
            .split_whitespace()
            .next()
            .unwrap_or("");
        if label.is_empty() {
            return;
        }
        if is_agent_ready_label(label) {
            self.set_agent_ready(true, cx);
            let l = self.label.clone();
            self.set_input(&l, "");
            return;
        }
        let label = label.to_owned();
        self.edit(
            "labels",
            &format!("+{label}"),
            cx,
            move |t| {
                if !t.labels.iter().any(|l| l.eq_ignore_ascii_case(&label)) {
                    t.labels.push(label);
                }
                Ok(())
            },
            |_, _| {},
        );
        let l = self.label.clone();
        self.set_input(&l, "");
    }

    pub fn remove_label(&mut self, label: &str, cx: &mut Context<Self>) {
        if is_agent_ready_label(label) {
            self.set_agent_ready(false, cx);
            return;
        }
        let label = label.to_owned();
        self.edit(
            "labels",
            &format!("-{label}"),
            cx,
            move |t| {
                t.labels.retain(|l| *l != label);
                Ok(())
            },
            |_, _| {},
        );
    }

    /// The "agent-ready" switch: the label and the user's yes, set or taken back together.
    pub fn set_agent_ready(&mut self, on: bool, cx: &mut Context<Self>) {
        self.edit_then(
            "agent-ready",
            &on.to_string(),
            cx,
            move |t| {
                if !on {
                    t.labels.retain(|l| !is_agent_ready_label(l));
                } else if !t.labels.iter().any(|l| is_agent_ready_label(l)) {
                    t.labels.push(AGENT_READY_LABEL.to_owned());
                }
                Ok(())
            },
            move |dirs, ws, t| switch_agent_ready(dirs, ws, t, on),
            |_, _| {},
        );
    }

    /// Whether the open Ticket may be worked on by a Ghost.
    #[cfg(test)]
    pub fn agent_ready(&self) -> bool {
        self.detail
            .as_ref()
            .is_some_and(|d| d.agent_ready == Some(true))
    }

    #[cfg(test)]
    pub fn allowed_by_line(&self) -> Option<String> {
        self.detail
            .as_ref()?
            .allowed_by
            .as_ref()
            .map(allowed_by_line)
    }

    pub fn set_priority(&mut self, p: Option<Priority>, cx: &mut Context<Self>) {
        self.edit(
            "priority",
            &format!("{p:?}"),
            cx,
            move |t| {
                t.priority = p;
                Ok(())
            },
            |_, _| {},
        );
    }

    /// Changes the state. Done takes an optional one-line `reason` and stamps `closed`; any
    /// other state clears both (as `kiln tickets set-state` does).
    pub fn set_state(&mut self, state: State, reason: Option<String>, cx: &mut Context<Self>) {
        if let Some(d) = &mut self.detail {
            d.closing = false;
        }
        self.edit(
            "state",
            &format!("{state:?} {reason:?}"),
            cx,
            move |t| {
                t.state = state;
                if state == State::Done {
                    t.closed.get_or_insert_with(now_utc);
                    if let Some(r) = reason.filter(|r| !r.is_empty()) {
                        t.close_reason = Some(r);
                    }
                } else {
                    t.closed = None;
                    t.close_reason = None;
                }
                Ok(())
            },
            |this, _| {
                let r = this.reason.clone();
                this.set_input(&r, "");
            },
        );
        cx.notify();
    }

    /// The Done button: asks for a close reason first.
    /// Turns the "Result cards" toggle of the open Ticket on or off.
    ///
    /// At `d.result_cards = on;`: The checkbox follows the click; a failed save puts it back.
    pub fn set_result_cards(&mut self, on: bool, cx: &mut Context<Self>) {
        let Some(d) = &mut self.detail else { return };
        d.result_cards = on;
        let (dirs, ws, id) = (self.dirs.clone(), self.ws.clone(), d.id.to_string());
        let written = d.id.clone();
        self.write(
            &format!("prefs {id}"),
            &on.to_string(),
            cx,
            move || kiln_core::ticket_prefs::set_result_cards(&dirs, &ws, &id, on),
            move |this, result, _| {
                let Some(d) = this.detail.as_mut().filter(|d| d.id == written) else {
                    return;
                };
                match result {
                    Ok(()) => {
                        d.error = None;
                        this.pulses.fire("result-cards");
                    }
                    Err(e) => {
                        d.result_cards = !on;
                        d.error = Some(format!("Could not save the preference: {e}"));
                    }
                }
            },
        );
        cx.notify();
    }

    pub fn result_cards(&self) -> bool {
        self.detail.as_ref().is_some_and(|d| d.result_cards)
    }

    /// Starts a Session bound to the open Ticket (the New Session path of the terminal area).
    pub fn start_session(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.detail.as_ref().map(|d| d.id.to_string()) else {
            return;
        };
        let result = self.area.update(cx, |a, acx| {
            a.start_session(MAIN_WINDOW, Binding::Ticket(id), acx)
        });
        if let Some(d) = &mut self.detail {
            d.error = result
                .err()
                .map(|e| format!("Could not start a Session: {e}"));
        }
        cx.notify();
    }

    /// Opens the Ticket's Working Doc in a doc tab, the webview or the browser; with `create`,
    /// makes it first when it does not exist.
    pub(super) fn open_working_doc(&mut self, create: bool, cx: &mut Context<Self>) {
        let Some(id) = self.detail.as_ref().map(|d| d.id.to_string()) else {
            return;
        };
        let result = self.area.update(cx, |a, acx| {
            a.open_working_doc(MAIN_WINDOW, &DocTarget::Ticket(id), create, acx)
        });
        if let Some(d) = &mut self.detail {
            d.error = result.err().map(|e| format!("Working Doc: {e}"));
            d.doc = existing_doc(&self.ws, &d.ticket);
        }
        cx.notify();
    }

    /// Shows the source of an HTML Working Doc in a File tab.
    pub(super) fn open_doc_as_file(&mut self, path: &Path, cx: &mut Context<Self>) {
        let result = self.area.update(cx, |a, acx| a.open_file(path, acx));
        if let Some(d) = &mut self.detail {
            d.error = result.err().map(|e| format!("Working Doc: {e}"));
        }
        cx.notify();
    }

    pub(super) fn open_in_editor(&mut self, cx: &mut Context<Self>) {
        let Some(d) = &mut self.detail else { return };
        d.error = open_in_default_app(&d.path)
            .err()
            .map(|e| format!("Could not open the file: {e}"));
        cx.notify();
    }
}
