//! The `## Comments` section of a Ticket body. Other body text is never touched.

use time::{OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339};

use super::file::content;

pub(crate) const HEADING: &str = "## Comments";

/// One comment line: `- <RFC 3339 UTC> <author>: <text>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub at: OffsetDateTime,
    pub author: String,
    pub text: String,
}

/// Line range `(heading, end)` of the first comments section; `end` is exclusive.
fn section(lines: &[&str]) -> Option<(usize, usize)> {
    let heading = lines
        .iter()
        .position(|l| content(l).trim_end() == HEADING)?;
    let end = lines[heading + 1..]
        .iter()
        .position(|l| content(l).starts_with("## "))
        .map_or(lines.len(), |p| heading + 1 + p);
    Some((heading, end))
}

fn parse_line(line: &str) -> Option<Comment> {
    let rest = line.strip_prefix("- ")?;
    let (stamp, rest) = rest.split_once(' ')?;
    let at = OffsetDateTime::parse(stamp, &Rfc3339)
        .ok()?
        .to_offset(UtcOffset::UTC);
    let (author, text) = rest.split_once(':')?;
    if author.is_empty() {
        return None;
    }
    Some(Comment {
        at,
        author: author.to_owned(),
        text: text.strip_prefix(' ').unwrap_or(text).to_owned(),
    })
}

pub(crate) fn parse(body: &str) -> Vec<Comment> {
    let lines: Vec<&str> = body.split_inclusive('\n').collect();
    let Some((heading, end)) = section(&lines) else {
        return Vec::new();
    };
    lines[heading + 1..end]
        .iter()
        .filter_map(|l| parse_line(content(l)))
        .collect()
}

/// Appends `line` (without terminator) to the comments section, creating it at the end of the
/// body when missing. The new line goes after the last existing comment.
pub(crate) fn insert(body: &mut String, eol: &str, line: &str) {
    let new_line = format!("{line}{eol}");
    let lines: Vec<&str> = body.split_inclusive('\n').collect();
    let out = match section(&lines) {
        Some((heading, end)) => {
            let at = (heading + 1..end)
                .rev()
                .find(|&i| parse_line(content(lines[i])).is_some())
                .map_or(heading + 1, |i| i + 1);
            let mut out = lines[..at].concat();
            if !out.is_empty() && !out.ends_with('\n') {
                out.push_str(eol);
            }
            out.push_str(&new_line);
            out.push_str(&lines[at..].concat());
            out
        }
        None => {
            let mut out = body.clone();
            if !out.is_empty() {
                if !out.ends_with('\n') {
                    out.push_str(eol);
                }
                if !out.trim().is_empty() && !out.ends_with(&format!("{eol}{eol}")) {
                    out.push_str(eol);
                }
            }
            out.push_str(HEADING);
            out.push_str(eol);
            out.push_str(&new_line);
            out
        }
    };
    *body = out;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_only_well_formed_lines_in_section() {
        let body = "intro\n\n## Comments\n- 2026-12-01T10:00:00Z kyle A: hi: there\nnot a comment\n- bad line\n\n## Other\n- 2026-12-01T11:00:00Z x: outside\n";
        let comments = parse(body);
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].author, "kyle A");
        assert_eq!(comments[0].text, "hi: there");
    }

    #[test]
    fn insert_creates_section_then_appends_after_last_comment() {
        let mut body = "Text".to_owned();
        insert(&mut body, "\n", "- 2026-12-01T10:00:00Z a: one");
        assert_eq!(body, "Text\n\n## Comments\n- 2026-12-01T10:00:00Z a: one\n");
        insert(&mut body, "\n", "- 2026-12-01T11:00:00Z b: two");
        assert_eq!(
            body,
            "Text\n\n## Comments\n- 2026-12-01T10:00:00Z a: one\n- 2026-12-01T11:00:00Z b: two\n"
        );
    }
}
