//! Acceptance criteria: the task lines under an "Acceptance criteria" heading in a Ticket's body
//! (ADR-0033; docs/FORMATS.md, "Acceptance criteria").

use std::path::Path;

use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use super::{LOCK_TIMEOUT, Ticket};
use crate::error::{Error, Result};
use crate::settings::write_atomic;
use crate::workspace::Workspace;

const HEADING: &str = "Acceptance criteria";

/// One task line under the heading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Criterion {
    /// The line's own text, without markup; nested lines are criteria of their own.
    pub text: String,
    pub ticked: bool,
    /// Byte offset in the body of the character between the brackets.
    mark: usize,
}

impl Criterion {
    /// Byte offset, in the text given to [`criteria`], of the character between the brackets.
    pub fn mark(&self) -> usize {
        self.mark
    }
}

/// The criteria in `body`, in file order: under every such heading (any level and case), up to the
/// next heading of the same or a higher level.
pub fn criteria(body: &str) -> Vec<Criterion> {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS | Options::ENABLE_STRIKETHROUGH;
    let mut out: Vec<Criterion> = Vec::new();
    // Level of the heading whose section is being read.
    let mut section: Option<HeadingLevel> = None;
    let mut heading: Option<(HeadingLevel, String)> = None;
    let mut in_line = false;
    for (event, range) in Parser::new_ext(body, options).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                if section.is_some_and(|open| level <= open) {
                    section = None;
                }
                heading = Some((level, String::new()));
                in_line = false;
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some((level, title)) = heading.take()
                    && title.trim().eq_ignore_ascii_case(HEADING)
                {
                    section.get_or_insert(level);
                }
            }
            Event::TaskListMarker(ticked) if section.is_some() => {
                out.push(Criterion {
                    text: String::new(),
                    ticked,
                    // The range ends with `[c]`, but can start with the tabs before it.
                    mark: range.end - 2,
                });
                in_line = true;
            }
            Event::Text(t) | Event::Code(t) => {
                if let Some((_, title)) = heading.as_mut() {
                    title.push_str(&t);
                } else if in_line && let Some(last) = out.last_mut() {
                    last.text.push_str(&t);
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if in_line && let Some(last) = out.last_mut() {
                    last.text.push(' ');
                }
            }
            Event::Start(Tag::List(_) | Tag::CodeBlock(_) | Tag::BlockQuote(_))
            | Event::End(TagEnd::Item | TagEnd::Paragraph) => in_line = false,
            _ => {}
        }
    }
    for c in &mut out {
        c.text = c.text.trim().to_owned();
    }
    out
}

/// Ticks or unticks criterion `n` (from 1) of the Ticket at `path`, under the Workspace lock.
/// Only the character between its brackets changes: `updated` and every other byte stay. Returns
/// whether the file changed.
pub fn set_criterion(ws: &Workspace, path: &Path, n: usize, ticked: bool) -> Result<bool> {
    change_criterion(ws, path, n, None, ticked)
}

/// [`set_criterion`] for a click: refuses, writing nothing, unless criterion `n` still reads
/// `expected`, so a file changed since it was shown does not get another line ticked.
pub fn tick_criterion(
    ws: &Workspace,
    path: &Path,
    n: usize,
    expected: &str,
    ticked: bool,
) -> Result<bool> {
    change_criterion(ws, path, n, Some(expected), ticked)
}

fn change_criterion(
    ws: &Workspace,
    path: &Path,
    n: usize,
    expected: Option<&str>,
    ticked: bool,
) -> Result<bool> {
    let _lock = ws.lock(LOCK_TIMEOUT)?;
    let mut ticket = Ticket::read(path)?;
    let found = criteria(ticket.body());
    let Some(criterion) = n.checked_sub(1).and_then(|i| found.get(i)) else {
        return Err(Error::NoCriterion {
            id: ticket.id.to_string(),
            n,
            count: found.len(),
        });
    };
    if expected.is_some_and(|text| text != criterion.text) {
        return Err(Error::CriterionChanged {
            id: ticket.id.to_string(),
            n,
        });
    }
    if criterion.ticked == ticked {
        return Ok(false);
    }
    write_mark(&mut ticket, path, n, criterion.mark, ticked)?;
    Ok(true)
}

/// Writes the mark of criterion `n`, refusing when the byte at `mark` is not between `[` and `]`.
fn write_mark(ticket: &mut Ticket, path: &Path, n: usize, mark: usize, ticked: bool) -> Result<()> {
    let bytes = ticket.body().as_bytes();
    let before = mark.checked_sub(1).and_then(|i| bytes.get(i));
    if before != Some(&b'[') || bytes.get(mark + 1) != Some(&b']') {
        return Err(Error::CriterionMark {
            id: ticket.id.to_string(),
            n,
        });
    }
    ticket
        .doc
        .body
        .replace_range(mark..=mark, if ticked { "x" } else { " " });
    write_atomic(path, ticket.doc.to_text().as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(body: &str) -> Vec<(String, bool)> {
        criteria(body)
            .into_iter()
            .map(|c| (c.text, c.ticked))
            .collect()
    }

    fn line(text: &str, ticked: bool) -> (String, bool) {
        (text.to_owned(), ticked)
    }

    #[test]
    fn only_lines_under_the_heading_count() {
        let body = "- [ ] before\n\n## Acceptance criteria\n\n- [x] one\n- [ ] two\n\
                    - [ ] three `code`\n\n## Notes\n\n- [x] a\n- [ ] b\n";
        assert_eq!(
            lines(body),
            [
                line("one", true),
                line("two", false),
                line("three code", false)
            ]
        );
    }

    #[test]
    fn any_level_and_case_deeper_headings_and_nesting_stay_inside() {
        let body = "# ACCEPTANCE CRITERIA\r\n- [ ] a\r\n  - [X] nested\r\n- plain\r\n\r\n\
                    ### Detail\r\n\r\n- [ ] deeper\r\n\r\n# Other\r\n- [ ] no\r\n\r\n\
                    ### acceptance criteria\r\n\r\n- [ ] later\r\n";
        assert_eq!(
            lines(body),
            [
                line("a", false),
                line("nested", true),
                line("deeper", false),
                line("later", false)
            ]
        );
    }

    #[test]
    fn code_blocks_and_tickets_without_the_heading_have_none() {
        assert!(lines("- [ ] a\n## Acceptance\n- [ ] b\n").is_empty());
        assert!(lines("## Acceptance criteria\n\n```\n- [ ] a\n```\n").is_empty());
    }

    #[test]
    fn the_mark_is_between_the_brackets() {
        let body = "## Acceptance criteria\n\n- [ ] a\n\n- [x] loose\n";
        for c in criteria(body) {
            assert_eq!(&body[c.mark - 1..c.mark], "[");
            assert_eq!(&body[c.mark + 1..c.mark + 2], "]");
        }
        assert_eq!(criteria(body).len(), 2);
    }

    #[test]
    fn tabs_after_the_list_marker_do_not_move_the_mark() {
        let found = ["-\t\t[ ] first\n", "1.  \t[ ] second\n"].map(|line| {
            let body = format!("## Acceptance criteria\n\n{line}");
            let mark = criteria(&body)[0].mark;
            body[mark - 1..mark + 2].to_owned()
        });
        assert_eq!(found, ["[ ]", "[ ]"]);
    }

    #[test]
    fn a_mark_outside_brackets_is_refused_and_the_file_stays() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kiln-1.md");
        let raw = "---\nid: kiln-1\ntitle: T\ncreated: 2026-01-01T00:00:00Z\nupdated: 2026-01-01T00:00:00Z\n---\n## Acceptance criteria\n\n-\t\t[ ] a\n";
        std::fs::write(&path, raw).unwrap();
        let mut ticket = Ticket::read(&path).unwrap();
        let mark = criteria(ticket.body())[0].mark;
        for wrong in [0, mark - 1, mark + 1, ticket.body().len()] {
            let err = write_mark(&mut ticket, &path, 1, wrong, true).unwrap_err();
            assert!(matches!(err, Error::CriterionMark { .. }), "{err}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), raw);
        }
    }
}
