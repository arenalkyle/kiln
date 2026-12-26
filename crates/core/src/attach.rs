//! Attaching a Session's result to the Working Doc (8.1): one `## Result: Session ...` section
//! appended to the Ticket's (or External stub's) `doc.md`. Existing bytes are never rewritten
//! (the file is opened for append). An HTML or URL Working Doc is left alone: the section goes
//! to a sibling `results.md` in the ticket folder. Format: `docs/FORMATS.md`, "Working Doc".

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::cards::{Card, CardStore};
use crate::decide;
use crate::dirs::Dirs;
use crate::drift::short_id;
use crate::error::{Error, Result};
use crate::index::Index;
use crate::result::{self, ResultText};
use crate::session::{Binding, SessionState};
use crate::ticket::{Ticket, validate_external_id};
use crate::workdoc::{self, DocKind, WorkingDoc};
use crate::workspace::Workspace;

/// Name of the sibling file used when the Working Doc is HTML or a link.
pub const RESULTS_FILE: &str = "results.md";

/// What an attach did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attached {
    /// The markdown file that now holds the section.
    pub path: PathBuf,
    /// The file did not exist before.
    pub created: bool,
    /// The Working Doc is HTML or a link, so the section went to `results.md` instead.
    pub redirected: bool,
    /// The section was already there; nothing was written.
    pub already: bool,
}

/// `## Result: Session <short id> (YYYY-MM-DD HH:MM)` (UTC).
pub fn section_heading(session: &str, when: OffsetDateTime) -> String {
    let t = when.to_offset(time::UtcOffset::UTC);
    format!(
        "## Result: Session {} ({:04}-{:02}-{:02} {:02}:{:02})",
        short_id(session),
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute()
    )
}

/// Where the section goes for `binding`, as `(file, redirected, created)`; creates the Working
/// Doc when there is none.
fn target(ws: &Workspace, binding: &Binding) -> Result<(PathBuf, bool, bool)> {
    match binding {
        Binding::Scratch => Err(Error::Card(
            "a Scratch Session has no Working Doc to attach to".into(),
        )),
        Binding::Ticket(id) => {
            let ticket = read_ticket(ws, id)?;
            let found = workdoc::resolve_for_ticket(ws, &ticket);
            let existed = matches!(&found, Some(WorkingDoc::File { path, .. }) if path.is_file());
            let doc = match &found {
                Some(d) => d.clone(),
                None => workdoc::create_for_ticket(ws, &ticket)?,
            };
            match doc {
                WorkingDoc::File {
                    path,
                    kind: DocKind::Markdown,
                } => {
                    if !path.is_file() {
                        workdoc::create_for_ticket(ws, &ticket)?;
                    }
                    Ok((path, false, !existed))
                }
                _ => {
                    let path = ws
                        .tickets_dir()
                        .join(ticket.id.to_string())
                        .join(RESULTS_FILE);
                    let created = !path.is_file();
                    Ok((path, true, created))
                }
            }
        }
        Binding::External { id, .. } => {
            validate_external_id(id)?;
            let found = workdoc::resolve_for_external(ws, id);
            let created_doc = found.is_none();
            let doc = match found {
                Some(d) => d,
                None => {
                    let title = workdoc::stub_title(ws, id);
                    workdoc::create_for_external(ws, id, title.as_deref())?
                }
            };
            match doc {
                WorkingDoc::File {
                    path,
                    kind: DocKind::Markdown,
                } => Ok((path, false, created_doc)),
                _ => {
                    let path = ws.external_dir().join(id).join(RESULTS_FILE);
                    let created = !path.is_file();
                    Ok((path, true, created))
                }
            }
        }
    }
}

fn read_ticket(ws: &Workspace, id: &str) -> Result<Ticket> {
    let path = ws.tickets_dir().join(format!("{id}.md"));
    if !path.is_file() {
        return Err(Error::TicketNotFound(id.to_owned()));
    }
    Ticket::read(&path)
}

/// Heading of a new `results.md`.
fn results_heading(ws: &Workspace, binding: &Binding) -> String {
    match binding {
        Binding::Ticket(id) => read_ticket(ws, id).map_or_else(
            |_| format!("# Results: {id}\n"),
            |t| format!("# Results: {}\n", t.title),
        ),
        Binding::External { id, .. } => format!("# Results: {id}\n"),
        Binding::Scratch => String::new(),
    }
}

/// The markdown appended for one result: heading, blank line, text, blank line, facts line.
pub fn section(session: &str, when: OffsetDateTime, text: &str, facts: &str) -> String {
    let mut out = section_heading(session, when);
    out.push_str("\n\n");
    out.push_str(text.trim_end());
    out.push_str("\n\n");
    out.push_str(facts.trim());
    out.push('\n');
    out
}

/// Appends `section` (which starts with `heading`) after a blank line, in the file's own line
/// ending style. Returns false, writing nothing, when `heading` is already in the file. The
/// existing bytes are never touched.
fn append_section(path: &Path, heading: &str, section: &str) -> Result<bool> {
    let existing = match fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(Error::io("read", path, e)),
    };
    let existing_text = String::from_utf8_lossy(&existing);
    if existing_text.lines().any(|l| l.trim_end() == heading) {
        return Ok(false);
    }
    let crlf = existing_text.contains("\r\n");
    let eol = if crlf { "\r\n" } else { "\n" };
    let mut add = String::new();
    if !existing.is_empty() {
        let trailing = existing
            .iter()
            .rev()
            .filter(|b| **b != b'\r')
            .take_while(|b| **b == b'\n')
            .count();
        add.push_str(&eol.repeat(2usize.saturating_sub(trailing)));
    }
    let body = section.replace("\r\n", "\n");
    add.push_str(&if crlf {
        body.replace('\n', "\r\n")
    } else {
        body
    });
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| Error::io("open", path, e))?;
    file.write_all(add.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|e| Error::io("write", path, e))?;
    Ok(true)
}

/// Attaches one result to the Working Doc of `binding`.
pub fn attach_result(
    ws: &Workspace,
    binding: &Binding,
    session: &str,
    when: OffsetDateTime,
    text: &str,
    facts: &str,
) -> Result<Attached> {
    let (path, redirected, created) = target(ws, binding)?;
    if created && redirected {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| Error::io("create", dir, e))?;
        }
        fs::write(&path, results_heading(ws, binding)).map_err(|e| Error::io("write", &path, e))?;
    }
    let heading = section_heading(session, when);
    let wrote = append_section(&path, &heading, &section(session, when, text, facts))?;
    Ok(Attached {
        path,
        created,
        redirected,
        already: !wrote,
    })
}

fn parse_ts(v: Option<&Value>) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(v?.as_str()?, &Rfc3339).ok()
}

/// Carries out `attach` for a result card: the full result text again from the Session's log
/// (the card keeps at most [`result::MAX_RESULT_CHARS`]), else the card's own text.
pub fn attach_card(ws: &Workspace, dirs: &Dirs, card: &Card) -> Result<Attached> {
    if !card
        .meta
        .get("has_text")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return Err(Error::Card(
            "the Session left no final message to attach".into(),
        ));
    }
    let session = card
        .meta
        .get("text_session")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| {
            card.result
                .as_ref()
                .and_then(|r| r.facts.sessions.last().cloned())
        })
        .or_else(|| card.session.as_ref().map(|s| s.as_str().to_owned()))
        .ok_or_else(|| Error::Card("result card lacks its Session".into()))?;
    let binding = card
        .meta
        .get("binding")
        .and_then(Binding::from_json)
        .ok_or_else(|| Error::Card("result card lacks its binding".into()))?;
    let text = result::extract_from_log(&dirs.events_dir().join(format!("{session}.jsonl")))
        .map_or_else(|| card.body_md.clone(), |r| r.text);
    let facts = card.meta.get("facts").and_then(Value::as_str).unwrap_or("");
    let when = parse_ts(card.meta.get("ended")).unwrap_or(card.created);
    attach_result(ws, &binding, &session, when, &text, facts)
}

/// Attaches the result of an ended Session (CLI and the diff panel) and resolves its open result
/// card, if any, with `attach`, unless other Sessions are on that card too.
pub fn attach_session(
    index: &Index,
    dirs: &Dirs,
    session_id: &str,
) -> Result<(Attached, ResultText)> {
    let s = index.session(session_id)?;
    if s.state != SessionState::Ended {
        return Err(Error::Session(format!(
            "Session {} is still running; attach its result when it has ended",
            short_id(&s.id)
        )));
    }
    let found = result::extract_from_log(&dirs.events_dir().join(format!("{}.jsonl", s.id)))
        .ok_or_else(|| Error::Session(format!("Session {} left no final message", s.id)))?;
    let facts = result::facts_for(index, &s);
    let store = CardStore::new(dirs.cards_file());
    let _lock = decide::lock(&store)?;
    let attached = attach_result(
        index.workspace(),
        &s.binding,
        &s.id,
        result::ended_at(&s),
        &found.text,
        &facts,
    )?;
    let log = store.load()?;
    if let Some(card) = result::card_of(&log, &s.id)
        && card.is_open()
        && card
            .result
            .as_ref()
            .is_none_or(|r| r.facts.sessions.len() <= 1)
    {
        store.append_resolved(&card.id, "attach", OffsetDateTime::now_utc())?;
    }
    Ok((attached, found))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::ticket::create_ticket;

    fn ws() -> (tempfile::TempDir, Workspace) {
        let tmp = tempfile::tempdir().unwrap();
        let ws = Workspace::init(tmp.path().join("ws"), "kiln").unwrap();
        (tmp, ws)
    }

    fn when() -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap()
    }

    const SID: &str = "0000aaaaaaaa00000001";

    #[test]
    fn heading_is_short_id_and_utc_minute() {
        assert_eq!(
            section_heading(SID, when()),
            "## Result: Session 0000aaaaaaaa (2027-01-15 08:00)"
        );
    }

    #[test]
    fn creates_doc_md_with_the_ticket_title() {
        let (_t, ws) = ws();
        let t = create_ticket(&ws, "Login page", None).unwrap();
        let b = Binding::Ticket(t.id.to_string());
        let a = attach_result(
            &ws,
            &b,
            SID,
            when(),
            "All done.",
            "Duration 5s, no code changes, exit 0",
        )
        .unwrap();
        assert!(a.created && !a.redirected && !a.already);
        assert_eq!(
            a.path,
            ws.tickets_dir().join(t.id.to_string()).join("doc.md")
        );
        let text = fs::read_to_string(&a.path).unwrap();
        assert_eq!(
            text,
            "# Login page\n\n## Result: Session 0000aaaaaaaa (2027-01-15 08:00)\n\nAll done.\n\n\
             Duration 5s, no code changes, exit 0\n"
        );
    }

    #[test]
    fn appends_without_touching_existing_bytes() {
        let (_t, ws) = ws();
        let t = create_ticket(&ws, "T", None).unwrap();
        let b = Binding::Ticket(t.id.to_string());
        let doc = ws.tickets_dir().join(t.id.to_string()).join("doc.md");
        fs::create_dir_all(doc.parent().unwrap()).unwrap();
        for original in [
            "# T\n\nnotes without a final newline".to_owned(),
            "# T\n\nends with newline\n".to_owned(),
            "# T\n\nblank line after\n\n".to_owned(),
            "# T\r\n\r\ncrlf file\r\n".to_owned(),
            "\u{feff}# T \u{e9}\n- [ ] item\n".to_owned(),
        ] {
            fs::write(&doc, original.as_bytes()).unwrap();
            let a = attach_result(&ws, &b, SID, when(), "Result\n\nin two paragraphs", "facts")
                .unwrap();
            assert!(!a.created);
            let after = fs::read(&doc).unwrap();
            assert!(after.starts_with(original.as_bytes()), "{original:?}");
            let added = String::from_utf8(after[original.len()..].to_vec()).unwrap();
            let eol = if original.contains("\r\n") {
                "\r\n"
            } else {
                "\n"
            };
            assert!(
                added
                    .trim_start_matches(['\r', '\n'])
                    .starts_with("## Result: Session")
            );
            let joined = format!("{original}{added}");
            assert!(
                joined.contains(&format!("{eol}{eol}## Result")),
                "{joined:?}"
            );
            assert!(
                !joined.contains(&format!("{eol}{eol}{eol}## Result")),
                "{joined:?}"
            );
            let again = attach_result(&ws, &b, SID, when(), "Result", "facts").unwrap();
            assert!(again.already);
            assert_eq!(fs::read(&doc).unwrap(), after);
        }
    }

    #[test]
    fn html_and_url_working_docs_get_a_sibling_results_md() {
        let (_t, ws) = ws();
        let t = create_ticket(&ws, "Spec", None).unwrap();
        let id = t.id.to_string();
        let dir = ws.tickets_dir().join(&id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("doc.html"), "<h1>x</h1>").unwrap();
        let b = Binding::Ticket(id.clone());
        let a = attach_result(&ws, &b, SID, when(), "Found it.", "facts").unwrap();
        assert!(a.redirected && a.created);
        assert_eq!(a.path, dir.join(RESULTS_FILE));
        assert_eq!(
            fs::read_to_string(dir.join("doc.html")).unwrap(),
            "<h1>x</h1>"
        );
        let text = fs::read_to_string(&a.path).unwrap();
        assert!(text.starts_with("# Results: Spec\n\n## Result: Session"));
        assert!(!dir.join("doc.md").exists());

        let t2 = create_ticket(&ws, "Linked", None).unwrap();
        crate::ticket::edit_ticket(&ws, &ws.tickets_dir().join(format!("{}.md", t2.id)), |t| {
            t.working_doc = Some("https://example.test/doc".into());
            Ok(())
        })
        .unwrap();
        let a2 = attach_result(
            &ws,
            &Binding::Ticket(t2.id.to_string()),
            SID,
            when(),
            "r",
            "f",
        )
        .unwrap();
        assert!(a2.redirected);
        assert!(a2.path.ends_with(RESULTS_FILE));
    }

    #[test]
    fn external_stub_docs_and_scratch() {
        let (_t, ws) = ws();
        crate::ticket::ensure_external_stub(&ws, "UX-692", "https://x.test/UX-692").unwrap();
        let b = Binding::External {
            id: "UX-692".into(),
            url: "https://x.test/UX-692".into(),
        };
        let a = attach_result(&ws, &b, SID, when(), "r", "f").unwrap();
        assert_eq!(a.path, ws.external_dir().join("UX-692").join("doc.md"));
        assert!(
            fs::read_to_string(&a.path)
                .unwrap()
                .starts_with("# UX-692\n\n## Result")
        );
        assert!(matches!(
            attach_result(&ws, &Binding::Scratch, SID, when(), "r", "f"),
            Err(Error::Card(_))
        ));
        assert!(matches!(
            attach_result(
                &ws,
                &Binding::Ticket("kiln-9".into()),
                SID,
                when(),
                "r",
                "f"
            ),
            Err(Error::TicketNotFound(_))
        ));
    }
}
