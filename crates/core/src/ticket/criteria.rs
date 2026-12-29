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
                    mark: range.start + 1,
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
    if criterion.ticked == ticked {
        return Ok(false);
    }
    let mark = criterion.mark;
    ticket
        .doc
        .body
        .replace_range(mark..=mark, if ticked { "x" } else { " " });
    write_atomic(path, ticket.doc.to_text().as_bytes())?;
    Ok(true)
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
}
