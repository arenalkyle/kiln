use super::FocusTarget;
use super::TicketsSidebar;
use super::open::body_text;
use crate::timeline_view::TimelineView;
use crate::ui::Pulses;
use gpui::Context;
use gpui::Entity;
use gpui::prelude::*;
use kiln_core::Dirs;
use kiln_core::Workspace;
#[cfg(test)]
use kiln_core::md::BlockKind;
use kiln_core::md::Doc;
use kiln_core::settings::Repo;
use kiln_core::ticket::State;
use kiln_core::ticket::Ticket;
use kiln_core::ticket::TicketId;
use kiln_core::ticket::edit_ticket;
use kiln_core::workdoc;
use kiln_core::workdoc::WorkingDoc;
use std::path::PathBuf;

/// The Ticket open in the detail view.
pub(super) struct Detail {
    pub(super) id: TicketId,
    pub(super) path: PathBuf,
    pub(super) ticket: Ticket,
    /// The title as last read from or written to the file.
    pub(super) loaded_title: String,
    /// The file's title changed on disk while the title input held unsaved text.
    pub(super) disk_note: bool,
    /// Asking for a one-line close reason.
    pub(super) closing: bool,
    pub(super) error: Option<String>,
    /// The Ticket's Working Doc when it exists now (a file or a link).
    pub(super) doc: Option<WorkingDoc>,
    /// The body (without comments) parsed for the markdown view.
    pub(super) body: Doc,
    /// The "Result cards" toggle (a viewing preference kept in local app data).
    pub(super) result_cards: bool,
    /// The user let a Ghost work on the Ticket (the label alone does not); `None` until read.
    pub(super) agent_ready: Option<bool>,
    pub(super) allowed_by: Option<TicketId>,
    /// The `repo` that counts, and the Ticket that names it.
    pub(super) repo: Option<(String, TicketId)>,
    /// `[[repos]]` and the pinned folders of Settings, once read.
    pub(super) places: Option<(Vec<Repo>, Vec<PathBuf>)>,
    /// The repository picker is open.
    pub(super) picking_repo: bool,
    /// The usage line is grown into its counts.
    pub(super) usage_open: bool,
    pub(super) timeline: Entity<TimelineView>,
}

/// The Working Doc of `ticket` if its file exists (or it is a link).
pub(super) fn existing_doc(ws: &Workspace, ticket: &Ticket) -> Option<WorkingDoc> {
    workdoc::resolve_for_ticket(ws, ticket).filter(|d| match d {
        WorkingDoc::File { path, .. } => path.is_file(),
        WorkingDoc::Url(_) => true,
    })
}

impl TicketsSidebar {
    pub fn detail_id(&self) -> Option<String> {
        self.detail.as_ref().map(|d| d.id.to_string())
    }

    pub fn detail_ticket(&self) -> Option<&Ticket> {
        self.detail.as_ref().map(|d| &d.ticket)
    }

    /// The timeline of the open Ticket (tests).
    #[cfg(test)]
    pub fn timeline(&self) -> Option<&Entity<TimelineView>> {
        self.detail.as_ref().map(|d| &d.timeline)
    }

    /// Which task lines of the open Ticket are drawn ticked.
    #[cfg(test)]
    pub(crate) fn detail_boxes(&self) -> Vec<bool> {
        let blocks = self.detail.iter().flat_map(|d| &d.body.blocks);
        blocks
            .filter_map(|b| match &b.kind {
                BlockKind::List { items, .. } => Some(items),
                _ => None,
            })
            .flatten()
            .filter_map(|i| i.checked)
            .collect()
    }

    pub fn detail_error(&self) -> Option<&str> {
        self.detail.as_ref().and_then(|d| d.error.as_deref())
    }

    /// Runs `work` off the UI thread after the writes asked before it, then `done` here. A
    /// repeat of the latest write still waiting for `target` does nothing.
    pub(super) fn write<T: Send + 'static>(
        &mut self,
        target: &str,
        op: &str,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let Some(turn) = self.writes.begin(target, op) else {
            return;
        };
        let id = turn.id;
        let job = cx.background_spawn(turn.run(work));
        cx.spawn(async move |this, cx| {
            let out = job.await;
            let _ = this.update(cx, |this, cx| {
                this.writes.finish(id);
                done(this, out, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn open_from_area(&mut self, id: &str, cx: &mut Context<Self>) {
        self.open_detail(id, cx);
    }

    pub(super) fn escape(&mut self, cx: &mut Context<Self>) {
        if self.detail.is_some() {
            self.close_detail(cx);
        } else {
            self.focus_request = Some(FocusTarget::List);
            cx.notify();
        }
    }

    /// Opens the detail view of the Ticket `id` (a no-op when the index does not know it).
    ///
    /// At `let timeline = match &self.detail`: The same Ticket opened again keeps its timeline as
    /// it was.
    pub fn open_detail(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(found) = self
            .snapshot
            .tickets
            .iter()
            .find(|t| t.id.to_string().eq_ignore_ascii_case(id))
        else {
            return;
        };
        let (tid, path) = (found.id.clone(), found.path.clone());
        let tid_text = tid.to_string();
        if self.detail.as_ref().is_none_or(|d| d.id != tid) {
            self.pulses = Pulses::default();
        }
        match Ticket::read(&path) {
            Ok(ticket) => {
                self.selected = Some(tid.to_string());
                let title = ticket.title.clone();
                let timeline = match &self.detail {
                    Some(d) if d.id == tid => d.timeline.clone(),
                    _ => cx.new(|_| {
                        TimelineView::new(
                            self.ws.clone(),
                            self.dirs.clone(),
                            self.area.clone(),
                            tid_text.clone(),
                        )
                    }),
                };
                self.detail = Some(Detail {
                    timeline,
                    id: tid,
                    path,
                    loaded_title: title.clone(),
                    doc: existing_doc(&self.ws, &ticket),
                    body: Doc::parse(&body_text(ticket.body())),
                    result_cards: kiln_core::ticket_prefs::TicketPrefs::load(&self.dirs)
                        .result_cards(&self.ws, &tid_text),
                    agent_ready: None,
                    allowed_by: None,
                    repo: None,
                    places: None,
                    picking_repo: false,
                    usage_open: false,
                    ticket,
                    disk_note: false,
                    closing: false,
                    error: None,
                });
                let open = tid_text.clone();
                self.area
                    .update(cx, |a, acx| a.set_detail_ticket(Some(open), acx));
                for i in [
                    self.comment.clone(),
                    self.label.clone(),
                    self.reason.clone(),
                ] {
                    self.set_input(&i, "");
                }
                let t = self.title.clone();
                self.set_input(&t, &title);
                self.focus_request = Some(FocusTarget::List);
                self.refresh_ghost(cx);
                self.read_places(cx);
            }
            Err(e) => self.notice = Some(format!("Could not open {id}: {e}")),
        }
        cx.notify();
    }

    pub fn close_detail(&mut self, cx: &mut Context<Self>) {
        if self.detail.take().is_some() {
            self.area
                .update(cx, |a, acx| a.set_detail_ticket(None, acx));
            self.scroll_to_selected = true;
            self.focus_request = Some(FocusTarget::List);
            cx.notify();
        }
    }

    /// Re-reads the open Ticket after the index changed. Unsaved title text is kept; when the
    /// file's title also changed, the detail shows a "changed on disk" note.
    pub(super) fn reload_detail(&mut self, cx: &mut Context<Self>) {
        self.refresh_ghost(cx);
        let typed = self.title.read(cx).value().to_string();
        let Some(d) = &mut self.detail else { return };
        let fresh = match Ticket::read(&d.path) {
            Ok(t) => t,
            Err(e) => {
                d.error = Some(format!("Could not re-read the file: {e}"));
                return;
            }
        };
        if fresh.render().ok() == d.ticket.render().ok() {
            return;
        }
        d.doc = existing_doc(&self.ws, &fresh);
        d.body = Doc::parse(&body_text(fresh.body()));
        let title_changed = fresh.title != d.loaded_title;
        let untouched = typed == d.loaded_title;
        d.loaded_title = fresh.title.clone();
        let new_title = fresh.title.clone();
        d.ticket = fresh;
        d.error = None;
        self.refresh_ghost(cx);
        let Some(d) = &mut self.detail else { return };
        if title_changed {
            d.disk_note = !untouched;
            if untouched {
                let input = self.title.clone();
                self.set_input(&input, &new_title);
            }
        }
    }

    /// Applies `change` to the open Ticket through core (round-trip safe) off the UI thread,
    /// then syncs the index. On success the detail element `done` pulses and `after` runs.
    ///
    /// At `(Err(e), None) => this.notice = …`: Another Ticket is open by now: say so where it can
    /// be seen.
    pub(super) fn edit(
        &mut self,
        done: &'static str,
        op: &str,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Ticket) -> kiln_core::Result<()> + Send + 'static,
        after: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        self.edit_then(done, op, cx, change, |_, _, _| Ok(()), after);
    }

    /// [`Self::edit`], with `record` run on the written Ticket in the same background job.
    pub(super) fn edit_then(
        &mut self,
        done: &'static str,
        op: &str,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Ticket) -> kiln_core::Result<()> + Send + 'static,
        record: impl FnOnce(&Dirs, &Workspace, &Ticket) -> kiln_core::Result<()> + Send + 'static,
        after: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        let Some(d) = &self.detail else { return };
        let (ws, path, id) = (self.ws.clone(), d.path.clone(), d.id.to_string());
        let written = path.clone();
        let dirs = self.dirs.clone();
        self.write(
            &id.clone(),
            &format!("{done} {op}"),
            cx,
            move || {
                let ticket = edit_ticket(&ws, &path, change)?;
                record(&dirs, &ws, &ticket)?;
                Ok::<_, kiln_core::Error>(ticket)
            },
            move |this, result, cx| {
                let open = this.detail.as_mut().filter(|d| d.path == written);
                match (result, open) {
                    (Ok(t), open) => {
                        if let Some(d) = open {
                            d.loaded_title = t.title.clone();
                            d.body = Doc::parse(&body_text(t.body()));
                            d.ticket = t;
                            d.error = None;
                            this.refresh_ghost(cx);
                            this.pulses.fire(done);
                            after(this, cx);
                        }
                        this.refresh(cx);
                    }
                    (Err(e), Some(d)) => {
                        d.error = Some(e.to_string());
                        this.refresh(cx);
                    }
                    (Err(e), None) => this.notice = Some(format!("Could not save {id}: {e}")),
                }
            },
        );
    }

    /// Whether a Ticket write is unfinished.
    pub fn saving(&self) -> bool {
        self.writes.busy()
    }

    pub fn begin_close(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = &mut self.detail
            && d.ticket.state != State::Done
        {
            d.closing = true;
            cx.notify();
        }
    }
}
